//! 軌的指令（studio-ui §1.9、§2.2「歌詞 ▸ 軌 ▸」；design/dialogs §6；Qt 版 `apps/karastella_studio/tracks.py`）。
//! 新增翻譯軌、羅馬字軌、同時歌詞軌，刪除，與軌設定。
//!
//! - **新增軌**：一個對話框（名稱、語言、種類、拼寫系統、預設聲部、排序），直接套用、一步復原（核心 `add_track`）。
//!   種類由選單決定、不能改；排序預設排在非主軌的最後（PV-38）。
//! - **刪除目前軌**：主軌不能刪；確認對話框寫明軌名、行數、有自己時間的行數（`delete_info`），預設按鈕是「取消」，
//!   按鈕上寫明會跟著不見的時間個數；`delete_track`，一步復原。選取在那條軌上時核心會改成它所屬的主歌詞行。
//! - **軌設定**：作用在目前軌（「翻譯」面板有焦點時是面板選的軌，否則是選取所在的軌；沒有選取時是主軌）。
//!   主軌的種類固定、沒有排序那一列。種類改成翻譯或羅馬字會拿掉這條軌的讀音，羅馬字改成別的種類會拿掉拼寫系統：
//!   核心 `track_plan` 先試算，`needs_review` 時開影響預覽（dialogs §2），按「套用」才 `track_commit`（照修訂號）。
//! - **移到軌**：子選單是其他的軌（照軌的排序）加「新的軌…」（新增軌的對話框，按鈕寫「新增並移過去」，
//!   沒套用就不建軌——核心的 `MoveTarget::New` 讓「新增＋搬移」算一步復原）。沒有丟失、也不用你選的直接套用；
//!   否則開影響預覽：搬過去的行一列，從主軌搬出而配對改不過去的行一列、每一列一個下拉（取消配對／刪除這一行），
//!   改了當場重算整份。略過的原樣行寫在摘要。
//! - **配對到行**：選取是一行非主軌的行（只選一行）時才做；清單是「不配對」＋主歌詞的歌詞行（照歌詞表的行號與
//!   文字）。選了就寫明同一條軌上誰會被改成不配對（`pair_info`）；`pair_to`，一步復原。選取不對時只寫狀態列、不開對話框。
//! - **重新對齊到行**：作用在目前軌、主軌上不做。`realign_plan(track, keep)` 的每一行是「原配對 → 新配對」，
//!   影響預覽逐列勾選，取消勾選的加進 `keep` 當場重算；照抄主行時間的翻譯行換配對時會跟著平移，寫在「丟什麼」欄。
//! - **翻譯行的時間照主行**：只在翻譯、羅馬字軌上可用，一律先預覽；不改的行照 `Followed.skipped` 寫原因。
//! - **顯示或隱藏軌**：`view_tracks` 給「檢視 ▸ 顯示…軌 ▸」子選單的內容，`set_hidden` 切換；
//!   不進復原歷史、不算未存變更（存在專案的工作狀態），隱藏選取所在的軌時核心會把選取改成主歌詞行。
//! - 語言照 `ir.schema.json` 的語言標籤檢查：打的時候就寫明不合，套用停用（核心仍是最終權威，refusal `BadLang`）。
//! - 打點模式中不做（狀態列說明）。Slint 沒有強制回應的對話框：開著時主視窗照樣能操作，套用時核心照修訂號檢查。

use std::cell::RefCell;
use std::rc::Rc;

use karastella_core::edit::session::{
    DeleteInfo, FollowPlan, FollowRefusal, MovePlan, MoveRefusal, MoveTarget, RealignPlan,
    RealignRefusal, Session, TrackRefusal, TrackSpec,
};
use karastella_core::ir::{Id, LineKind, Part, TrackRole};
use slint::{ComponentHandle, Model};

use crate::studio_transform::plain;

/// 這個模組做的指令（`studio_menus_data.rs` 的 ID）。
pub const IDS: &[&str] = &[
    "lyric.track.addTranslation",
    "lyric.track.addRomanization",
    "lyric.track.addSimultaneous",
    "lyric.track.settings",
    "lyric.track.delete",
    "lyric.pairTo",
    "lyric.moveToTrack.new",
    "lyric.track.realign",
    "lyric.track.followMain",
];

/// 種類下拉列的順序（Qt 版 `ROLES`）。
pub const ROLES: [TrackRole; 3] = [
    TrackRole::Translation,
    TrackRole::Romanization,
    TrackRole::Simultaneous,
];

/// 預設聲部下拉列的順序（Qt 版 `PARTS`；第一項是「無」）。
pub const PARTS: [Option<Part>; 5] = [
    None,
    Some(Part::Lead),
    Some(Part::Backing),
    Some(Part::Adlib),
    Some(Part::Chorus),
];

/// 拼寫系統的候選（Qt 版 `SCHEMES`）。
pub const SCHEMES: [&str; 4] = ["hepburn", "kunrei", "pinyin", "jyutping"];

fn t(s: &str) -> String {
    plain(crate::tc("Tracks", "", s))
}

/// Qt 版把這句放在別的畫面時，照那個情境查（原文一樣才翻得到）。
/// 新增軌的三個指令 → 要新增的種類。
#[must_use]
pub fn role_of(id: &str) -> Option<TrackRole> {
    match id {
        "lyric.track.addTranslation" => Some(TrackRole::Translation),
        "lyric.track.addRomanization" => Some(TrackRole::Romanization),
        "lyric.track.addSimultaneous" => Some(TrackRole::Simultaneous),
        _ => None,
    }
}

/// 指令能不能用（Qt 版 `update_enabled`）：都要有開著的文件、不在打點模式；
/// 「刪除目前軌」另外要目前軌不是主軌（`current`＝目前軌的種類，算不出來時 None）。
#[must_use]
pub fn enabled(id: &str, has_session: bool, tapping: bool, current: Option<TrackRole>) -> bool {
    if !IDS.contains(&id) || !has_session || tapping {
        return false;
    }
    let non_main = current.is_some_and(|r| r != TrackRole::Main);
    match id {
        // 刪除目前軌、配對到行、重新對齊到行：主軌上不做
        // （配對到行的「只選一行」在按下去時由核心的 refusal 擋，所以這裡不用知道選取的形狀）
        "lyric.track.delete" | "lyric.pairTo" | "lyric.track.realign" => non_main,
        // 移到軌 ▸ 新的軌…：有選取就能做（搬不了的在按下去時由核心的 refusal 擋）
        "lyric.moveToTrack.new" => current.is_some(),
        // 翻譯行的時間照主行：只在翻譯、羅馬字軌
        "lyric.track.followMain" => matches!(
            current,
            Some(TrackRole::Translation | TrackRole::Romanization)
        ),
        _ => true,
    }
}

/// 目前軌的種類（給 [`enabled`] 用）。`panel_track`：「翻譯」面板有焦點時面板選的軌，否則 None（＝照選取）。
#[must_use]
pub fn current_role(s: &Session, panel_track: Option<Id>) -> Option<TrackRole> {
    s.track_spec(panel_track).map(|(_, spec)| spec.role)
}

/// 刪除目前軌的確認那一段字（Qt 版 `DeleteDialog`）：說明與「刪除」按鈕。
#[must_use]
pub fn delete_texts(name: &str, info: &DeleteInfo) -> (String, String) {
    let message = t("刪除「{0}」：{1} 行，其中 {2} 行有獨立的時間。可用 Ctrl+Z 復原。")
        .replace("{0}", name)
        .replace("{1}", &info.lines.to_string())
        .replace("{2}", &info.timed_lines.to_string());
    let ok = if info.times > 0 {
        t("刪除（含 {0} 個時間）(&D)").replace("{0}", &info.times.to_string())
    } else {
        t("刪除(&D)")
    };
    (message, ok)
}

/// 種類的字。
#[must_use]
pub fn role_text(role: TrackRole) -> String {
    match role {
        TrackRole::Main => t("主歌詞"),
        TrackRole::Translation => t("翻譯"),
        TrackRole::Romanization => t("羅馬字"),
        TrackRole::Simultaneous => t("同時歌詞"),
    }
}

/// 聲部的字（None＝無）。
#[must_use]
pub fn part_text(part: Option<Part>) -> String {
    match part {
        None => t("無"),
        Some(Part::Lead) => t("主唱"),
        Some(Part::Backing) => t("伴唱"),
        Some(Part::Adlib) => t("即興"),
        Some(Part::Chorus) => t("合唱"),
    }
}

/// 做不了的原因（Qt 版 `refusal_text`）。
#[must_use]
pub fn refusal_text(r: TrackRefusal) -> String {
    match r {
        TrackRefusal::ReadOnly => t("此文件僅供檢視，無法修改。"),
        TrackRefusal::NoSelection => t("先選一行。"),
        TrackRefusal::MainTrack => t("主歌詞軌無法刪除，亦無法變更種類。"),
        TrackRefusal::NotOneLine => t("先選一行翻譯、羅馬字或同時歌詞的行（只選一行）。"),
        TrackRefusal::BadTarget => t("找不到指定的主歌詞行。"),
        TrackRefusal::BadLang => t("語言請以語言標籤表示，例如 ja、zh-Hant、en。"),
        TrackRefusal::AlreadyPaired => t("此軌上已有配對到該主歌詞行的行。"),
        TrackRefusal::Unchanged => t("設定沒有變。"),
        TrackRefusal::Stale => t("文件已變更，請重新執行。"),
    }
}

/// 語言標籤的樣子（`ir.schema.json` 的 lang：`^[A-Za-z]{2,8}(-[A-Za-z0-9]{1,8})*$`）。
/// 和核心 `edit/session/tracks.rs` 的 `lang_ok` 同一條規則——這裡只為了打字時就能寫明不合，核心仍是最終權威。
#[must_use]
pub fn lang_ok(s: &str) -> bool {
    let mut parts = s.split('-');
    let first = parts.next().unwrap_or("");
    (2..=8).contains(&first.len())
        && first.chars().all(|c| c.is_ascii_alphabetic())
        && parts.all(|p| (1..=8).contains(&p.len()) && p.chars().all(|c| c.is_ascii_alphanumeric()))
}

/// 重新對齊到行做不了的原因（Qt 版 `refusal_text` 的 `main_track_realign`、`realign_unchanged`）。
#[must_use]
pub fn realign_refusal_text(r: RealignRefusal) -> String {
    match r {
        RealignRefusal::ReadOnly => t("此文件僅供檢視，無法修改。"),
        RealignRefusal::NoSelection => t("先選一行。"),
        RealignRefusal::MainTrack => {
            t("「重新對齊到行」僅適用於翻譯、羅馬字或同時歌詞軌，不適用於主歌詞軌。")
        }
        RealignRefusal::Unchanged => t("配對均已對齊，無需變更。"),
        RealignRefusal::Stale => t("文件已變更，請重新執行。"),
    }
}

/// 翻譯行的時間照主行做不了的原因。
#[must_use]
pub fn follow_refusal_text(r: FollowRefusal) -> String {
    match r {
        FollowRefusal::ReadOnly => t("此文件僅供檢視，無法修改。"),
        FollowRefusal::NoSelection => t("先選一行。"),
        FollowRefusal::NotTranslation => t("「翻譯行的時間依主行」僅適用於翻譯或羅馬字軌。"),
        FollowRefusal::Unchanged => t("這條軌的行均已依照主行，無需變更。"),
        FollowRefusal::Stale => t("文件已變更，請重新執行。"),
    }
}

/// 不改的原因（`Followed::skipped`）。
#[must_use]
pub fn follow_skip_text(why: &str) -> String {
    match why {
        "no_pair" => t("沒有配對：不改"),
        "no_main_head" => t("配對的主行沒有行頭：不改"),
        other => other.to_string(),
    }
}

/// 下拉或預覽裡太長的行文字截短。
#[must_use]
pub fn short(text: &str, max: usize) -> String {
    let n = text.chars().count();
    if n <= max {
        return text.to_string();
    }
    let kept: String = text.chars().take(max).collect();
    format!("{kept}…")
}

/// 配對寫成字（給預覽的改前改後欄）：主歌詞的行號，或「不配對」。
#[must_use]
pub fn pair_label(s: &Session, line: Option<Id>) -> String {
    line.map_or_else(
        || t("不配對"),
        |id| t("第 {0} 行").replace("{0}", &crate::studio_table::line_label(s, id)),
    )
}

/// 移到軌做不了的原因（Qt 版 `refusal_text` 的 `bad_target_track`、`nothing_to_move`）。
#[must_use]
pub fn move_refusal_text(r: MoveRefusal) -> String {
    match r {
        MoveRefusal::ReadOnly => t("此文件僅供檢視，無法修改。"),
        MoveRefusal::NoSelection => t("先選一行。"),
        MoveRefusal::BadTarget => t("選取的行已在這條軌上。"),
        MoveRefusal::NothingToMove => t("原樣行無法移至其他軌。"),
        MoveRefusal::BadSpec(e) => refusal_text(e),
        MoveRefusal::Stale => t("文件已變更，請重新執行。"),
    }
}

/// 「移到軌 ▸」子選單的內容：(軌, 軌名)，照軌的排序，不含選取所在的軌。
#[must_use]
pub fn move_targets(s: &Session) -> Vec<(Id, String)> {
    let here = s.selection().line.map(|(t, _)| t);
    s.document()
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, x)| Some(x.id) != here)
        .map(|(i, x)| (x.id, crate::studio_table::track_name(&s.track_label(i))))
        .collect()
}

/// 孤兒行的兩個選擇（下拉的字；0＝取消配對、1＝刪除這一行）。
#[must_use]
pub fn orphan_options() -> Vec<String> {
    vec![t("解除配對（保留該行）"), t("刪除這一行")]
}

/// 移到軌的預覽列：先是搬過去時會拿掉讀音的行，再是配對改不過去的行（要你選）。第二份和列一一對應：這一列的下拉
/// 是替哪一行選的（沒有下拉的列是 None）。
#[must_use]
pub fn move_rows(
    s: &Session,
    plan: &MovePlan,
) -> (Vec<crate::studio_impact::Row>, Vec<Option<Id>>) {
    use crate::studio_impact::{Outcome, Pick, Row};
    let mut rows: Vec<Row> = plan
        .moved
        .iter()
        .filter(|x| x.readings_touched)
        .map(|x| Row {
            line: crate::studio_table::line_label(s, x.line),
            place: t("讀音"),
            before: if x.readings > 0 {
                t("{0} 份讀音").replace("{0}", &x.readings.to_string())
            } else {
                short(&x.text, 40)
            },
            after: t("（移除）"),
            result: if x.reading_times > 0 {
                Outcome::Loses
            } else {
                Outcome::Modified
            },
            lost: if x.reading_times > 0 {
                t("{0} 個逐字時間").replace("{0}", &x.reading_times.to_string())
            } else {
                "—".into()
            },
            choice: "—".into(),
            pick: Pick::None,
            jump: Some((x.line, None)),
            readings: 0,
        })
        .collect();
    let mut picks = vec![None; rows.len()];
    picks.extend(plan.orphans.iter().map(|x| Some(x.line)));
    rows.extend(plan.orphans.iter().map(|x| {
        let loses = x.delete && x.times > 0;
        Row {
            line: crate::studio_table::line_label(s, x.line),
            place: t("配對行：{0}").replace("{0}", &short(&x.text, 40)),
            before: t("配對到第 {0} 行")
                .replace("{0}", &crate::studio_table::line_label(s, x.owner)),
            after: if x.delete {
                t("（刪除）")
            } else {
                t("不配對")
            },
            result: if loses {
                Outcome::Loses
            } else {
                Outcome::Choose
            },
            lost: if loses {
                t("{0} 個時間").replace("{0}", &x.times.to_string())
            } else {
                "—".into()
            },
            choice: String::new(),
            pick: Pick::Options(orphan_options(), usize::from(x.delete)),
            jump: Some((x.line, None)),
            readings: 0,
        }
    }));
    (rows, picks)
}

/// 移到軌的摘要與會丟幾個時間。
#[must_use]
pub fn move_summary(plan: &MovePlan, target_name: &str) -> (String, usize) {
    let losses = plan
        .moved
        .iter()
        .map(|x| x.reading_times)
        .chain(plan.orphans.iter().filter(|x| x.delete).map(|x| x.times))
        .sum();
    let mut parts = vec![crate::tf(
        "Tracks",
        "將 {0} 行移至「{1}」",
        &[&plan.moved.len().to_string(), target_name],
    )];
    if plan.moved.iter().any(|x| x.readings_touched) {
        parts.push(t("翻譯、羅馬字軌不含讀音，移入的讀音將被移除"));
    }
    if !plan.orphans.is_empty() {
        parts.push(t(
            "移出主軌的行，其配對行無法重新配對：請選擇解除配對或刪除配對行",
        ));
    }
    if plan.skipped > 0 {
        parts.push(crate::tf(
            "Tracks",
            "略過 {0} 行原樣行（原樣行無法移至其他軌）。",
            &[&plan.skipped.to_string()],
        ));
    }
    (parts.join(&crate::tc("Segmenting", "", "；")), losses)
}

/// 配對到行的清單：（顯示的字, 主歌詞行；None＝不配對），第一項一定是「不配對」。
/// 行號與文字照歌詞表（`row_view`），只列主歌詞軌的歌詞行（原樣行、資訊行不能當配對的對象）。
#[must_use]
pub fn pair_lines(s: &Session) -> Vec<(String, Option<Id>)> {
    let mut out = vec![(t("不配對"), None)];
    let Some(main) = s.document().main_track() else {
        return out;
    };
    let (main_id, lyric) = (
        main.id,
        main.lines
            .iter()
            .filter(|l| l.kind == LineKind::Lyric)
            .map(|l| l.id)
            .collect::<std::collections::HashSet<Id>>(),
    );
    for i in 0..s.row_count() {
        let Some(v) = s.row_view(i) else { continue };
        if v.track != main_id || !lyric.contains(&v.line) {
            continue;
        }
        let text: String = v.units.iter().map(|u| u.text.as_str()).collect();
        out.push((
            t("第 {0} 行：{1}")
                .replace("{0}", &v.number.to_string())
                .replace("{1}", &short(&text, 40)),
            Some(v.line),
        ));
    }
    out
}

/// 選了這個配對之後要寫明的事（`number`＝同一條軌上原本配對到它、會被改成不配對的那一行在軌裡第幾行）。
#[must_use]
pub fn pair_note(number: Option<usize>) -> String {
    match number {
        Some(k) => {
            t("此軌中原本配對到這一行主歌詞的 #{0} 將改為不配對。").replace("{0}", &k.to_string())
        }
        None => String::new(),
    }
}

/// 「檢視 ▸ 顯示翻譯軌 ▸」「▸ 顯示同時歌詞軌 ▸」子選單的內容：(軌, 軌名, 顯示中)，照軌的排序只列 `roles` 這幾種。
#[must_use]
pub fn view_tracks(s: &Session, roles: &[TrackRole]) -> Vec<(Id, String, bool)> {
    let hidden = s.hidden_tracks();
    s.document()
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, x)| roles.contains(&x.role))
        .map(|(i, x)| {
            (
                x.id,
                crate::studio_table::track_name(&s.track_label(i)),
                !hidden.contains(&x.id),
            )
        })
        .collect()
}

/// 預覽裡的文字（沒有文字時「—」）。
fn text_or_dash(text: &str) -> String {
    if text.is_empty() {
        "—".into()
    } else {
        short(text, 40)
    }
}

/// 重新對齊到行的預覽列（`kept` 的行是取消勾選、保留原配對的）。照抄主行時間的翻譯，開始跟著平移到新配對那一行。
#[must_use]
pub fn realign_rows(s: &Session, plan: &RealignPlan) -> Vec<crate::studio_impact::Row> {
    let at = |pair: String, ms: i64| {
        t("{0}（開始 {1}）")
            .replace("{0}", &pair)
            .replace("{1}", &crate::studio_table::time_text(ms))
    };
    plan.items
        .iter()
        .map(|x| {
            let before = pair_label(s, x.old);
            let after = pair_label(s, if x.kept { x.old } else { x.new });
            let (before, after) = match x.shift {
                Some((a, b)) => (at(before, a), at(after, if x.kept { a } else { b })),
                None => (before, after),
            };
            crate::studio_impact::Row {
                line: crate::studio_table::line_label(s, x.line),
                place: text_or_dash(&x.text),
                before,
                after,
                result: crate::studio_impact::Outcome::Modified,
                lost: "—".into(),
                choice: if x.shift.is_some() {
                    t("重新配對並平移開始")
                } else {
                    t("重新配對")
                },
                pick: crate::studio_impact::Pick::Check(!x.kept),
                jump: Some((x.line, None)),
                readings: 0,
            }
        })
        .collect()
}

/// 重新對齊到行的說明。
fn realign_note(s: &Session, plan: &RealignPlan) -> String {
    let doc = s.document();
    let track = doc.tracks.iter().find(|x| x.id == plan.track);
    if track.is_some_and(|x| x.role == TrackRole::Simultaneous) {
        t(
            "同時歌詞軌僅重新配對有時間的行，時間不變；取消勾選的列保留原配對，其餘依時間重疊重新計算。",
        )
    } else {
        t(
            "先依時間（開始相同的主歌詞行）、再依行序重新配對；時間不變，僅沿用主行時間的行在配對變更時，開始時間隨之平移至新配對的行。取消勾選的列保留原配對。",
        )
    }
}

/// 翻譯行的時間照主行的預覽列。
#[must_use]
pub fn follow_rows(s: &Session, plan: &FollowPlan) -> Vec<crate::studio_impact::Row> {
    use crate::studio_impact::Outcome;
    let one = |ms: Option<i64>| ms.map_or_else(|| "—".to_string(), crate::studio_table::time_text);
    let span = |(head, end): (Option<i64>, Option<i64>)| {
        t("{0} ～ {1}")
            .replace("{0}", &one(head))
            .replace("{1}", &one(end))
    };
    plan.items
        .iter()
        .map(|x| crate::studio_impact::Row {
            line: crate::studio_table::line_label(s, x.line),
            place: text_or_dash(&x.text),
            before: span(x.before),
            after: span(x.after),
            result: if x.skipped.is_some() {
                Outcome::Skipped
            } else {
                Outcome::Modified
            },
            lost: "—".into(),
            choice: x.skipped.map_or_else(|| t("依主行"), follow_skip_text),
            pick: crate::studio_impact::Pick::None,
            jump: Some((x.line, None)),
            readings: 0,
        })
        .collect()
}

/// 畫面的狀態（純邏輯：下拉列什麼、哪幾列出現、能不能套用、交回核心的 [`TrackSpec`]）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    /// 新增軌（false＝軌設定）
    pub adding: bool,
    /// 目前軌是主軌（種類與排序鎖住）
    pub main: bool,
    /// 種類下拉列的種類（主軌時只有主歌詞一項、停用）
    pub roles: Vec<TrackRole>,
    pub role_index: usize,
    /// 拼寫系統的候選（可以打清單以外的值；Qt 版可編輯下拉）
    pub schemes: Vec<String>,
    /// 拼寫系統（空白＝不指定）
    pub scheme: String,
    pub part_index: usize,
    pub name: String,
    pub lang: String,
    /// 在非主軌裡第幾條（1 起）
    pub order: usize,
    pub order_max: usize,
}

impl View {
    /// `spec`：軌設定時的目前設定，新增時只看 `role`。`others`：目前有幾條非主軌。
    #[must_use]
    pub fn new(adding: bool, spec: &TrackSpec, others: usize) -> View {
        let main = spec.role == TrackRole::Main;
        let roles = if main {
            vec![TrackRole::Main]
        } else {
            ROLES.to_vec()
        };
        let role_index = roles.iter().position(|r| *r == spec.role).unwrap_or(0);
        // 拼寫系統：候選四種、可以打別的（Qt 版 setEditable；撤）
        let schemes: Vec<String> = SCHEMES.iter().map(|s| (*s).to_string()).collect();
        let scheme = spec.scheme.clone().unwrap_or_default();
        let part_index = PARTS
            .iter()
            .position(|p| *p == spec.default_part)
            .unwrap_or(0);
        // 排序：新增時多一條（預設排最後＝PV-38）；軌設定時照目前的位置
        let order_max = (others + usize::from(adding)).max(1);
        let order = if adding {
            order_max
        } else {
            spec.order.map_or(order_max, |o| (o + 1).min(order_max))
        };
        View {
            adding,
            main,
            roles,
            role_index,
            schemes,
            scheme,
            part_index,
            name: spec.name.clone().unwrap_or_default(),
            lang: spec.lang.clone().unwrap_or_default(),
            order,
            order_max,
        }
    }

    /// 選著的種類。
    #[must_use]
    pub fn role(&self) -> TrackRole {
        self.roles
            .get(self.role_index)
            .copied()
            .unwrap_or(TrackRole::Translation)
    }

    /// 拼寫系統那一列只有羅馬字出現。
    #[must_use]
    pub fn show_scheme(&self) -> bool {
        self.role() == TrackRole::Romanization
    }

    /// 排序那一列主軌沒有。
    #[must_use]
    pub fn show_order(&self) -> bool {
        !self.main
    }

    /// 種類下拉能不能操作：主軌的種類固定；新增時也能換（Qt 版 TrackDialog 同；
    /// 之前新增時鎖住、照選單決定）。
    #[must_use]
    pub fn role_enabled(&self) -> bool {
        !self.main
    }

    /// 要寫明的問題（空＝沒問題）。
    #[must_use]
    pub fn warn(&self) -> String {
        if self.lang.trim().is_empty() || lang_ok(self.lang.trim()) {
            String::new()
        } else {
            t("語言請以語言標籤表示，例如 ja、zh-Hant、en。")
        }
    }

    #[must_use]
    pub fn can_apply(&self) -> bool {
        self.warn().is_empty()
    }

    /// 交回核心的設定。
    #[must_use]
    pub fn spec(&self) -> TrackSpec {
        let role = self.role();
        let clean = |s: &str| {
            let s = s.trim();
            (!s.is_empty()).then(|| s.to_string())
        };
        TrackSpec {
            role,
            name: clean(&self.name),
            lang: clean(&self.lang),
            scheme: (role == TrackRole::Romanization)
                .then(|| clean(&self.scheme))
                .flatten(),
            default_part: PARTS.get(self.part_index).copied().flatten(),
            order: (role != TrackRole::Main).then(|| self.order.saturating_sub(1)),
        }
    }
}

/// 對話框上的字。欄位標籤留著助記符：Alt＋字母把焦點移到欄位（KBuddy，PV-502）。
fn texts(adding: bool, moving: bool) -> crate::TrackText {
    let k = |s: &str| crate::tc("Tracks", "", s);
    crate::TrackText {
        title: if adding {
            t("新增軌")
        } else {
            t("軌設定")
        }
        .into(),
        name: k("名稱(&N)：").into(),
        name_hint: t("（空白＝依種類自動命名）").into(),
        lang: k("語言(&L)：").into(),
        lang_hint: t("例：ja、zh-Hant、en").into(),
        role: k("種類(&K)：").into(),
        scheme: k("拼寫系統(&S)：").into(),
        part: k("預設聲部(&P)：").into(),
        order: k("排序（第幾條）(&O)：").into(),
        note: t(
            "預設聲部：此軌上未標示聲部的單位，在 Studio 的聲部顯示、桌面歌詞與匯出 ASS 時視為此聲部。",
        )
        .into(),
        cancel: t("取消").into(),
        apply: if moving {
            t("新增並移過去(&A)")
        } else if adding {
            t("新增(&A)")
        } else {
            t("套用(&A)")
        }
        .into(),
    }
}

/// 用目前開著的文件做事（沒有開著的文件時不呼叫、回 false）。
pub type WithSession = Rc<dyn Fn(&mut dyn FnMut(&mut Session)) -> bool>;

/// 主視窗交給軌的指令的東西。
#[derive(Clone)]
pub struct Host {
    pub with_session: WithSession,
    /// 打點模式中
    pub tapping: Rc<dyn Fn() -> bool>,
    /// 文件改了：歌詞表、預覽、時間軸重畫
    pub changed: Rc<dyn Fn()>,
    /// 狀態列
    pub status: Rc<dyn Fn(&str)>,
    /// 留住開著的影響預覽（主視窗的 `impact_dlg`）
    pub keep_impact: Rc<dyn Fn(crate::StudioImpactDialog)>,
    /// 「翻譯」面板有焦點時面板選的軌（沒有時回 None＝照選取）
    pub panel_track: Rc<dyn Fn() -> Option<Id>>,
}

/// 軌的指令。
pub struct Tracks {
    host: Host,
    dlg: RefCell<Option<crate::StudioTrackDialog>>,
    /// 開著的刪除確認
    del: RefCell<Option<crate::StudioTrackDeleteDialog>>,
    /// 移到軌：目標、選「刪除」的配對行、預覽的每一列是替哪一行選的、搬移的行數、修訂號
    move_target: RefCell<Option<MoveTarget>>,
    move_delete: RefCell<Vec<Id>>,
    move_picks: RefCell<Vec<Option<Id>>>,
    move_moved: std::cell::Cell<usize>,
    move_rev: std::cell::Cell<u64>,
    /// 軌對話框按下去之後要走「新增並移過去」
    move_new: std::cell::Cell<bool>,
    /// 開著的配對到行與它的清單
    pair: RefCell<Option<crate::StudioPairDialog>>,
    pair_rows: RefCell<Vec<(String, Option<Id>)>>,
    /// 重新對齊到行：取消勾選（保留原配對）的行，與那一份試算的行序、修訂號
    realign_keep: RefCell<Vec<Id>>,
    realign_lines: RefCell<Vec<Id>>,
    realign_rev: std::cell::Cell<u64>,
    /// 重新對齊到行的是哪一條軌（開的時候面板選的；沒有＝歌詞表選的那一條）
    realign_track: std::cell::Cell<Option<Id>>,
    view: RefCell<Option<View>>,
    /// 軌設定作用在哪一條軌（新增時 None）
    track: RefCell<Option<Id>>,
}

impl Tracks {
    #[must_use]
    pub fn new(host: Host) -> Rc<Tracks> {
        Rc::new(Tracks {
            host,
            dlg: RefCell::new(None),
            del: RefCell::new(None),
            move_target: RefCell::new(None),
            move_delete: RefCell::new(Vec::new()),
            move_picks: RefCell::new(Vec::new()),
            move_moved: std::cell::Cell::new(0),
            move_rev: std::cell::Cell::new(0),
            move_new: std::cell::Cell::new(false),
            pair: RefCell::new(None),
            pair_rows: RefCell::new(Vec::new()),
            realign_keep: RefCell::new(Vec::new()),
            realign_track: std::cell::Cell::new(None),
            realign_lines: RefCell::new(Vec::new()),
            realign_rev: std::cell::Cell::new(0),
            view: RefCell::new(None),
            track: RefCell::new(None),
        })
    }

    /// 分派一個指令；做不了的回 false（不是這個模組的 ID）。
    pub fn run(self: &Rc<Self>, id: &str) -> bool {
        if let Some(role) = role_of(id) {
            self.open_add(role);
            true
        } else if id == "lyric.track.settings" {
            self.open_settings();
            true
        } else if id == "lyric.track.delete" {
            self.open_delete();
            true
        } else if id == "lyric.moveToTrack.new" {
            self.open_move_new();
            true
        } else if id == "lyric.pairTo" {
            self.open_pair();
            true
        } else if id == "lyric.track.realign" {
            self.open_realign();
            true
        } else if id == "lyric.track.followMain" {
            self.open_follow();
            true
        } else {
            false
        }
    }

    fn say(&self, text: &str) {
        (self.host.status)(text);
    }

    /// 打點模式中不做。
    fn busy(&self) -> bool {
        if (self.host.tapping)() {
            self.say(&t("打點模式中無法變更軌。"));
            true
        } else {
            false
        }
    }

    /// 目前有幾條非主軌。
    fn others(&self) -> usize {
        let mut n = 0;
        (self.host.with_session)(&mut |s: &mut Session| {
            n = s
                .document()
                .tracks
                .iter()
                .filter(|x| x.role != TrackRole::Main)
                .count();
        });
        n
    }

    /// 軌名（歌詞表的同一套命名）。
    fn track_name(&self, track: Id) -> String {
        let mut name = String::from("?");
        (self.host.with_session)(&mut |s: &mut Session| {
            if let Some(i) = s.document().tracks.iter().position(|x| x.id == track) {
                name = crate::studio_table::track_name(&s.track_label(i));
            }
        });
        name
    }

    /// 開著的「新增軌／軌設定」（出圖用）。
    #[must_use]
    pub fn track_dialog(&self) -> Option<crate::StudioTrackDialog> {
        self.dlg
            .borrow()
            .as_ref()
            .map(ComponentHandle::clone_strong)
    }

    /// 開著的「配對到行」（出圖用）。
    #[must_use]
    pub fn pair_dialog(&self) -> Option<crate::StudioPairDialog> {
        self.pair
            .borrow()
            .as_ref()
            .map(ComponentHandle::clone_strong)
    }

    /// 開著的「刪除目前軌」確認（出圖用）。
    #[must_use]
    pub fn delete_dialog(&self) -> Option<crate::StudioTrackDeleteDialog> {
        self.del
            .borrow()
            .as_ref()
            .map(ComponentHandle::clone_strong)
    }

    /// 新增軌…
    pub fn open_add(self: &Rc<Self>, role: TrackRole) {
        if self.busy() {
            return;
        }
        let spec = TrackSpec {
            role,
            name: None,
            lang: None,
            scheme: None,
            default_part: None,
            order: None,
        };
        let view = View::new(true, &spec, self.others());
        *self.track.borrow_mut() = None;
        self.move_new.set(false);
        self.open(view, false);
    }

    /// 軌設定…（目前軌）
    pub fn open_settings(self: &Rc<Self>) {
        if self.busy() {
            return;
        }
        let want = (self.host.panel_track)();
        let mut found = None;
        (self.host.with_session)(&mut |s: &mut Session| {
            found = s.track_spec(want);
        });
        let Some((track, spec)) = found else {
            self.say(&refusal_text(TrackRefusal::NoSelection));
            return;
        };
        let view = View::new(false, &spec, self.others());
        *self.track.borrow_mut() = Some(track);
        self.move_new.set(false);
        self.open(view, false);
    }

    /// 刪除目前軌…
    pub fn open_delete(self: &Rc<Self>) {
        if self.busy() {
            return;
        }
        let want = (self.host.panel_track)();
        let mut found = None;
        (self.host.with_session)(&mut |s: &mut Session| {
            found = s.track_spec(want).map(|(id, _)| id);
        });
        let Some(track) = found else {
            self.say(&refusal_text(TrackRefusal::NoSelection));
            return;
        };
        let mut info = None;
        (self.host.with_session)(&mut |s: &mut Session| {
            info = Some(s.delete_info(track));
        });
        let info = match info {
            Some(Ok(x)) => x,
            Some(Err(e)) => {
                self.say(&refusal_text(e));
                return;
            }
            None => return,
        };
        let (message, ok) = delete_texts(&self.track_name(track), &info);
        let Ok(dlg) = crate::StudioTrackDeleteDialog::new() else {
            self.say(&t("無法開啟視窗。"));
            return;
        };
        dlg.set_text(crate::TrackDeleteText {
            title: t("刪除目前軌").into(),
            cancel: t("取消").into(),
        });
        dlg.set_message(message.into());
        dlg.set_ok(ok.into());
        let me = Rc::downgrade(self);
        let wk = dlg.as_weak();
        dlg.on_remove(move || {
            if let Some(d) = wk.upgrade() {
                let _ = crate::window_stack::hide(&d);
            }
            if let Some(me) = me.upgrade() {
                *me.del.borrow_mut() = None;
                let mut out = None;
                (me.host.with_session)(&mut |s: &mut Session| {
                    out = Some(s.delete_track(track).map(|_cs| ()));
                });
                me.done(out, &t("刪除目前軌"));
            }
        });
        let me = Rc::downgrade(self);
        let wk = dlg.as_weak();
        dlg.on_cancel(move || {
            if let Some(d) = wk.upgrade() {
                let _ = crate::window_stack::hide(&d);
            }
            if let Some(me) = me.upgrade() {
                *me.del.borrow_mut() = None;
            }
        });
        let _ = crate::window_stack::show(&dlg);
        crate::raise(dlg.window());
        *self.del.borrow_mut() = Some(dlg);
    }

    /// 移到軌 ▸ 其他的軌（子選單的一項；主視窗用 [`move_targets`] 列出來之後呼叫）。
    pub fn move_to(self: &Rc<Self>, target: Id) {
        if self.busy() {
            return;
        }
        self.start_move(MoveTarget::Track(target));
    }

    /// 移到軌 ▸ 新的軌…（新增軌的對話框，按鈕寫「新增並移過去」；取消就不建軌）
    pub fn open_move_new(self: &Rc<Self>) {
        if self.busy() {
            return;
        }
        // 種類預設同時歌詞（studio-ui §1.9）
        let spec = TrackSpec {
            role: TrackRole::Simultaneous,
            name: None,
            lang: None,
            scheme: None,
            default_part: None,
            order: None,
        };
        let view = View::new(true, &spec, self.others());
        *self.track.borrow_mut() = None;
        self.move_new.set(true);
        self.open(view, true);
    }

    /// 開始一次移到軌：沒有丟失也不用選就直接套用，否則開影響預覽。
    fn start_move(self: &Rc<Self>, target: MoveTarget) {
        self.move_delete.borrow_mut().clear();
        *self.move_target.borrow_mut() = Some(target);
        let Some((rows, summary, losses, direct)) = self.move_calc() else {
            return;
        };
        let rev = self.move_rev.get();
        if direct {
            self.move_apply(rev);
            return;
        }
        let me = Rc::downgrade(self);
        // 「改 N 處」寫搬移的行數（列出來的只有要拿掉讀音的、要你選的）
        let count = self.move_moved.get();
        let opened = crate::studio_impact::open(
            &t("移到軌"),
            &rows,
            &summary,
            losses,
            Some(count),
            move || {
                if let Some(me) = me.upgrade() {
                    me.move_apply(rev);
                }
            },
            |_| {},
        );
        match opened {
            Ok(d) => {
                let me = Rc::downgrade(self);
                crate::studio_impact::with_choices(
                    &d,
                    |_, _, _| {},
                    move |dlg, i, k| {
                        if let Some(me) = me.upgrade() {
                            me.move_option(dlg, i, k);
                        }
                    },
                );
                (self.host.keep_impact)(d);
            }
            Err(_) => self.say(&t("無法開啟視窗。")),
        }
    }

    /// 移到軌：照目前的選擇試算一次（回傳預覽要的列、摘要、會丟幾個時間、能不能直接套用）。
    fn move_calc(self: &Rc<Self>) -> Option<(Vec<crate::studio_impact::Row>, String, usize, bool)> {
        let target = self.move_target.borrow().clone()?;
        let del = self.move_delete.borrow().clone();
        let mut out = None;
        (self.host.with_session)(&mut |s: &mut Session| {
            out = Some(match s.move_plan(&target, &del) {
                Ok(plan) => {
                    // 這次才新建的軌還不在文件裡（按「套用」才建）
                    let name = if plan.created {
                        t("新的軌")
                    } else {
                        crate::studio_table::track_name(
                            &s.track_label(
                                s.document()
                                    .tracks
                                    .iter()
                                    .position(|x| x.id == plan.target)
                                    .unwrap_or(0),
                            ),
                        )
                    };
                    let (rows, picks) = move_rows(s, &plan);
                    let (summary, losses) = move_summary(&plan, &name);
                    Ok((
                        rows,
                        summary,
                        losses,
                        !plan.needs_review,
                        plan.revision,
                        plan.moved.len(),
                        picks,
                    ))
                }
                Err(e) => Err(e),
            });
        });
        match out {
            Some(Ok((rows, summary, losses, direct, rev, moved, picks))) => {
                self.move_rev.set(rev);
                self.move_moved.set(moved);
                *self.move_picks.borrow_mut() = picks;
                Some((rows, summary, losses, direct))
            }
            Some(Err(e)) => {
                self.say(&move_refusal_text(e));
                None
            }
            None => None,
        }
    }

    /// 移到軌：某一列的下拉改了（孤兒行的取消配對／刪除）→ 當場重算整份。
    fn move_option(self: &Rc<Self>, dlg: &crate::StudioImpactDialog, i: usize, k: usize) {
        let Some(line) = self.move_picks.borrow().get(i).copied().flatten() else {
            return;
        };
        {
            let mut del = self.move_delete.borrow_mut();
            if k == 1 {
                if !del.contains(&line) {
                    del.push(line);
                }
            } else {
                del.retain(|x| *x != line);
            }
        }
        if let Some((rows, summary, losses, _)) = self.move_calc() {
            let count = self.move_moved.get();
            crate::studio_impact::fill(dlg, &rows, &summary, losses, Some(count));
        }
    }

    fn move_apply(self: &Rc<Self>, revision: u64) {
        let mut out = None;
        (self.host.with_session)(&mut |s: &mut Session| {
            out = Some(s.move_commit(revision).map(|_cs| ()));
        });
        match out {
            Some(Ok(())) => self.applied(&t("移到軌")),
            Some(Err(e)) => self.say(&move_refusal_text(e)),
            None => {}
        }
    }

    /// 配對到行…
    pub fn open_pair(self: &Rc<Self>) {
        if self.busy() {
            return;
        }
        // 先試探：選取不是一行非主軌的行時只寫狀態列，不開對話框
        let (mut why, mut rows, mut now) = (None, Vec::new(), None);
        (self.host.with_session)(&mut |s: &mut Session| {
            if let Err(e) = s.pair_info(None) {
                why = Some(e);
                return;
            }
            rows = pair_lines(s);
            // 目前的配對（選取那一行的 pair）
            if let Some((tid, lid)) = s.selection().line {
                now = s
                    .document()
                    .tracks
                    .iter()
                    .find(|x| x.id == tid)
                    .and_then(|x| x.lines.iter().find(|l| l.id == lid))
                    .and_then(|l| l.pair);
            }
        });
        if let Some(e) = why {
            self.say(&refusal_text(e));
            return;
        }
        if rows.len() <= 1 {
            self.say(&refusal_text(TrackRefusal::BadTarget));
            return;
        }
        let index = rows.iter().position(|(_, id)| *id == now).unwrap_or(0);
        let Ok(dlg) = crate::StudioPairDialog::new() else {
            self.say(&t("無法開啟視窗。"));
            return;
        };
        dlg.set_text(crate::PairText {
            title: t("配對到行").into(),
            target: crate::tc("Tracks", "", "配對到主歌詞(&T)：").into(),
            cancel: t("取消").into(),
            // 按鈕的字留著助記符（KButton 畫面拿掉「&」）
            apply: crate::tc("Tracks", "", "套用(&A)").into(),
        });
        dlg.set_lines(slint::ModelRc::new(slint::VecModel::from(
            rows.iter()
                .map(|(x, _)| slint::SharedString::from(x.as_str()))
                .collect::<Vec<_>>(),
        )));
        dlg.set_target_index(i32::try_from(index).unwrap_or(0));
        *self.pair_rows.borrow_mut() = rows;
        self.pair_fill(&dlg);
        let me = Rc::downgrade(self);
        let wk = dlg.as_weak();
        dlg.on_changed(move || {
            if let (Some(me), Some(d)) = (me.upgrade(), wk.upgrade()) {
                me.pair_fill(&d);
            }
        });
        let me = Rc::downgrade(self);
        let wk = dlg.as_weak();
        dlg.on_apply(move || {
            if let (Some(me), Some(d)) = (me.upgrade(), wk.upgrade()) {
                let target = me.pair_target(&d);
                let _ = crate::window_stack::hide(&d);
                *me.pair.borrow_mut() = None;
                let mut out = None;
                (me.host.with_session)(&mut |s: &mut Session| {
                    out = Some(s.pair_to(target).map(|_cs| ()));
                });
                me.done(out, &t("配對到行"));
            }
        });
        let me = Rc::downgrade(self);
        let wk = dlg.as_weak();
        dlg.on_cancel(move || {
            if let Some(d) = wk.upgrade() {
                let _ = crate::window_stack::hide(&d);
            }
            if let Some(me) = me.upgrade() {
                *me.pair.borrow_mut() = None;
            }
        });
        let _ = crate::window_stack::show(&dlg);
        crate::raise(dlg.window());
        *self.pair.borrow_mut() = Some(dlg);
    }

    /// 下拉選著的主歌詞行。
    fn pair_target(&self, dlg: &crate::StudioPairDialog) -> Option<Id> {
        let i = usize::try_from(dlg.get_target_index()).unwrap_or(0);
        self.pair_rows.borrow().get(i).and_then(|(_, id)| *id)
    }

    /// 配對到行：選了之後重算說明與能不能套用。
    fn pair_fill(&self, dlg: &crate::StudioPairDialog) {
        let target = self.pair_target(dlg);
        let (mut note, mut can) = (String::new(), true);
        (self.host.with_session)(&mut |s: &mut Session| match s.pair_info(target) {
            Ok(other) => {
                let number = other.and_then(|id| {
                    s.row_of_line(id)
                        .and_then(|r| s.row_view(r))
                        .map(|v| v.number)
                });
                note = pair_note(number);
                can = true;
            }
            Err(e) => {
                note = refusal_text(e);
                can = false;
            }
        });
        dlg.set_note(note.into());
        dlg.set_can_apply(can);
    }

    /// 重新對齊到行…（一律先預覽；沒有要改的只寫狀態列）
    pub fn open_realign(self: &Rc<Self>) {
        if self.busy() {
            return;
        }
        self.realign_keep.borrow_mut().clear();
        // 開的時候就定下來：預覽打開後焦點不在面板，勾選重算時不可以換成別的軌
        self.realign_track.set((self.host.panel_track)());
        let Some((rows, summary, count)) = self.realign_calc() else {
            return;
        };
        let me = Rc::downgrade(self);
        let rev = self.realign_rev.get();
        let opened = crate::studio_impact::open(
            &t("重新對齊到行"),
            &rows,
            &summary,
            0,
            Some(count),
            move || {
                if let Some(me) = me.upgrade() {
                    me.realign_apply(rev);
                }
            },
            |_| {},
        );
        match opened {
            Ok(d) => {
                let me = Rc::downgrade(self);
                crate::studio_impact::with_choices(
                    &d,
                    move |dlg, rows, on| {
                        if let Some(me) = me.upgrade() {
                            me.realign_check(dlg, rows, on);
                        }
                    },
                    |_, _, _| {},
                );
                (self.host.keep_impact)(d);
            }
            Err(_) => self.say(&t("無法開啟視窗。")),
        }
    }

    /// 重新對齊到行：照目前的 `keep` 試算一次（回傳預覽要的列、摘要、會改幾行）。
    fn realign_calc(self: &Rc<Self>) -> Option<(Vec<crate::studio_impact::Row>, String, usize)> {
        let keep = self.realign_keep.borrow().clone();
        let track = self.realign_track.get();
        let mut out = None;
        (self.host.with_session)(&mut |s: &mut Session| {
            out = Some(match s.realign_plan(track, &keep) {
                Ok(plan) => {
                    let rows = realign_rows(s, &plan);
                    let changed = plan.changed();
                    Ok((
                        rows,
                        realign_note(s, &plan),
                        changed,
                        plan.revision,
                        plan.items.iter().map(|x| x.line).collect::<Vec<Id>>(),
                    ))
                }
                Err(e) => Err(e),
            });
        });
        match out {
            Some(Ok((rows, summary, changed, rev, lines))) => {
                self.realign_rev.set(rev);
                *self.realign_lines.borrow_mut() = lines;
                Some((rows, summary, changed))
            }
            Some(Err(e)) => {
                self.say(&realign_refusal_text(e));
                None
            }
            None => None,
        }
    }

    /// 重新對齊到行：某一列的勾選改了 → 加進或移出 `keep`，當場重算整份。
    fn realign_check(self: &Rc<Self>, dlg: &crate::StudioImpactDialog, rows: &[usize], on: bool) {
        let lines: Vec<Id> = {
            let all = self.realign_lines.borrow();
            rows.iter().filter_map(|&i| all.get(i).copied()).collect()
        };
        {
            let mut keep = self.realign_keep.borrow_mut();
            keep.retain(|x| !lines.contains(x));
            if !on {
                keep.extend(&lines);
            }
        }
        if let Some((rows, summary, count)) = self.realign_calc() {
            crate::studio_impact::fill(dlg, &rows, &summary, 0, Some(count));
        }
    }

    fn realign_apply(self: &Rc<Self>, revision: u64) {
        let mut out = None;
        (self.host.with_session)(&mut |s: &mut Session| {
            out = Some(s.realign_commit(revision).map(|_cs| ()));
        });
        match out {
            Some(Ok(())) => self.applied(&t("重新對齊到行")),
            Some(Err(e)) => self.say(&realign_refusal_text(e)),
            None => {}
        }
    }

    /// 翻譯行的時間照主行…（一律先預覽）
    pub fn open_follow(self: &Rc<Self>) {
        if self.busy() {
            return;
        }
        let want = (self.host.panel_track)();
        let mut out = None;
        (self.host.with_session)(&mut |s: &mut Session| {
            out = Some(match s.follow_main_plan(want) {
                Ok(plan) => {
                    let changed = plan.changed();
                    Ok((
                        follow_rows(s, &plan),
                        t(
                            "每一行的行頭與行尾將改為配對的主歌詞行的時間；行內的單位若有獨立的時間，將一併平移，間隔不變。沒有配對的行不變更。",
                        ),
                        changed,
                        plan.revision,
                    ))
                }
                Err(e) => Err(e),
            });
        });
        let (rows, summary, count, rev) = match out {
            Some(Ok(x)) => x,
            Some(Err(e)) => {
                self.say(&follow_refusal_text(e));
                return;
            }
            None => return,
        };
        let me = Rc::downgrade(self);
        match crate::studio_impact::open(
            &t("翻譯行的時間依主行"),
            &rows,
            &summary,
            0,
            Some(count),
            move || {
                if let Some(me) = me.upgrade() {
                    me.follow_apply(rev);
                }
            },
            |_| {},
        ) {
            Ok(d) => (self.host.keep_impact)(d),
            Err(_) => self.say(&t("無法開啟視窗。")),
        }
    }

    fn follow_apply(self: &Rc<Self>, revision: u64) {
        let mut out = None;
        (self.host.with_session)(&mut |s: &mut Session| {
            out = Some(s.follow_main_commit(revision).map(|_cs| ()));
        });
        match out {
            Some(Ok(())) => self.applied(&t("翻譯行的時間依主行")),
            Some(Err(e)) => self.say(&follow_refusal_text(e)),
            None => {}
        }
    }

    /// 顯示或隱藏一條軌（不進復原歷史、不算未存變更）。
    pub fn set_hidden(self: &Rc<Self>, track: Id, hidden: bool) {
        let mut out = None;
        (self.host.with_session)(&mut |s: &mut Session| {
            out = Some(s.set_track_hidden(track, hidden));
        });
        match out {
            Some(Ok(_)) => (self.host.changed)(),
            // 「沒有變」不用說什麼
            Some(Err(TrackRefusal::Unchanged)) => {}
            Some(Err(e)) => self.say(&refusal_text(e)),
            None => {}
        }
    }

    /// 「檢視 ▸ 顯示…軌 ▸」子選單的內容（主視窗接動態子選單時呼叫）。
    pub fn view_track_list(&self, roles: &[TrackRole]) -> Vec<(Id, String, bool)> {
        let mut out = Vec::new();
        (self.host.with_session)(&mut |s: &mut Session| {
            out = view_tracks(s, roles);
        });
        out
    }

    /// 開對話框（`moving` ＝「移到軌 ▸ 新的軌…」用的按鈕字）。
    fn open(self: &Rc<Self>, view: View, moving: bool) {
        let adding = view.adding;
        let Ok(dlg) = crate::StudioTrackDialog::new() else {
            self.say(&t("無法開啟視窗。"));
            return;
        };
        dlg.set_text(texts(adding, moving));
        *self.view.borrow_mut() = Some(view);
        self.fill(&dlg);
        let me = Rc::downgrade(self);
        let wk = dlg.as_weak();
        dlg.on_edited(move || {
            if let (Some(me), Some(d)) = (me.upgrade(), wk.upgrade()) {
                me.read(&d);
                me.fill(&d);
            }
        });
        let me = Rc::downgrade(self);
        let wk = dlg.as_weak();
        dlg.on_apply(move || {
            if let (Some(me), Some(d)) = (me.upgrade(), wk.upgrade()) {
                me.read(&d);
                let _ = crate::window_stack::hide(&d);
                *me.dlg.borrow_mut() = None;
                me.apply();
            }
        });
        let me = Rc::downgrade(self);
        let wk = dlg.as_weak();
        dlg.on_cancel(move || {
            if let Some(d) = wk.upgrade() {
                let _ = crate::window_stack::hide(&d);
            }
            if let Some(me) = me.upgrade() {
                *me.dlg.borrow_mut() = None;
            }
        });
        let _ = crate::window_stack::show(&dlg);
        crate::raise(dlg.window());
        *self.dlg.borrow_mut() = Some(dlg);
    }

    /// 畫面 → [`View`]（文字框是雙向綁定，下拉與數字框也是）。
    fn read(&self, dlg: &crate::StudioTrackDialog) {
        if let Some(v) = self.view.borrow_mut().as_mut() {
            v.name = dlg.get_name().to_string();
            v.lang = dlg.get_lang().to_string();
            v.role_index = usize::try_from(dlg.get_role_index()).unwrap_or(0);
            v.scheme = dlg.get_scheme().to_string();
            v.part_index = usize::try_from(dlg.get_part_index()).unwrap_or(0);
            v.order = usize::try_from(dlg.get_order()).unwrap_or(1).max(1);
        }
    }

    /// [`View`] → 畫面。
    fn fill(&self, dlg: &crate::StudioTrackDialog) {
        let Some(v) = self.view.borrow().clone() else {
            return;
        };
        let strings = |xs: Vec<String>| {
            slint::ModelRc::new(slint::VecModel::from(
                xs.iter()
                    .map(|x| slint::SharedString::from(x.as_str()))
                    .collect::<Vec<_>>(),
            ))
        };
        dlg.set_roles(strings(v.roles.iter().map(|r| role_text(*r)).collect()));
        dlg.set_role_index(i32::try_from(v.role_index).unwrap_or(0));
        dlg.set_role_enabled(v.role_enabled());
        dlg.set_schemes(strings(v.schemes.clone()));
        dlg.set_scheme(v.scheme.as_str().into());
        dlg.set_show_scheme(v.show_scheme());
        dlg.set_parts(strings(PARTS.iter().map(|p| part_text(*p)).collect()));
        dlg.set_part_index(i32::try_from(v.part_index).unwrap_or(0));
        dlg.set_show_order(v.show_order());
        dlg.set_order(i32::try_from(v.order).unwrap_or(1));
        dlg.set_order_max(i32::try_from(v.order_max).unwrap_or(1));
        dlg.set_name(v.name.as_str().into());
        dlg.set_lang(v.lang.as_str().into());
        dlg.set_warn(v.warn().into());
        dlg.set_can_apply(v.can_apply());
    }

    /// 按了「新增」或「套用」。
    fn apply(self: &Rc<Self>) {
        let Some(v) = self.view.borrow().clone() else {
            return;
        };
        let spec = v.spec();
        if self.move_new.replace(false) {
            // 移到軌 ▸ 新的軌…：新增與搬移算一步（核心的 MoveTarget::New）
            self.start_move(MoveTarget::New(spec));
            return;
        }
        if v.adding {
            let mut out = None;
            (self.host.with_session)(&mut |s: &mut Session| {
                out = Some(s.add_track(&spec).map(|(_, _cs)| ()));
            });
            self.done(out, &t("新增軌"));
            return;
        }
        let Some(track) = *self.track.borrow() else {
            return;
        };
        let mut plan = None;
        (self.host.with_session)(&mut |s: &mut Session| {
            plan = Some(s.track_plan(track, &spec));
        });
        let plan = match plan {
            Some(Ok(p)) => p,
            Some(Err(e)) => {
                self.say(&refusal_text(e));
                return;
            }
            None => return,
        };
        if !plan.needs_review {
            self.commit(plan.revision);
            return;
        }
        // 讀音或拼寫系統會被拿掉：先開影響預覽（Qt 版 `_review`）
        let name = self.track_name(track);
        let mut rows = Vec::new();
        if plan.readings > 0 || plan.reading_lines > 0 {
            rows.push(crate::studio_impact::Row {
                line: name.clone(),
                place: t("讀音"),
                before: t("{0} 行、{1} 份讀音")
                    .replace("{0}", &plan.reading_lines.to_string())
                    .replace("{1}", &plan.readings.to_string()),
                after: t("（移除）"),
                result: if plan.reading_times > 0 {
                    crate::studio_impact::Outcome::Loses
                } else {
                    crate::studio_impact::Outcome::Modified
                },
                lost: if plan.reading_times > 0 {
                    t("{0} 個逐字時間").replace("{0}", &plan.reading_times.to_string())
                } else {
                    "—".into()
                },
                choice: "—".into(),
                pick: crate::studio_impact::Pick::None,
                jump: None,
                readings: 0,
            });
        }
        if plan.scheme_removed {
            rows.push(crate::studio_impact::Row {
                line: name,
                place: t("拼寫系統"),
                before: "—".into(),
                after: t("（移除）"),
                result: crate::studio_impact::Outcome::Modified,
                lost: "—".into(),
                choice: "—".into(),
                pick: crate::studio_impact::Pick::None,
                jump: None,
                readings: 0,
            });
        }
        let me = Rc::downgrade(self);
        let revision = plan.revision;
        let count = rows.len();
        match crate::studio_impact::open(
            &t("軌設定"),
            &rows,
            &t("翻譯、羅馬字軌不掛讀音；只有羅馬字軌有拼寫系統。"),
            plan.reading_times,
            Some(count),
            move || {
                if let Some(me) = me.upgrade() {
                    me.commit(revision);
                }
            },
            |_| {},
        ) {
            Ok(d) => (self.host.keep_impact)(d),
            Err(_) => self.say(&t("無法開啟視窗。")),
        }
    }

    /// 套用軌設定（照修訂號）。
    fn commit(self: &Rc<Self>, revision: u64) {
        let mut out = None;
        (self.host.with_session)(&mut |s: &mut Session| {
            out = Some(s.track_commit(revision).map(|_cs| ()));
        });
        self.done(out, &t("軌設定"));
    }

    /// 套用成功：重畫、狀態列。
    fn applied(&self, what: &str) {
        (self.host.changed)();
        self.say(&crate::tc("TapTablet", "", "{0}：已套用（Ctrl+Z 復原）").replace("{0}", what));
    }

    fn done(&self, out: Option<Result<(), TrackRefusal>>, what: &str) {
        match out {
            Some(Ok(())) => {
                self.applied(what);
            }
            Some(Err(e)) => self.say(&refusal_text(e)),
            None => {}
        }
    }

    /// 測試用：`track.name:…`、`track.lang:…`、`track.role:<第幾個>`、`track.scheme:<第幾個>`、`track.part:<第幾個>`、
    /// `track.order:<第幾條>`、`track.apply`、`track.cancel`、`track.dump`。
    pub fn test_command(self: &Rc<Self>, cmd: &str) -> bool {
        if let Some(rest) = cmd.strip_prefix("pair.") {
            let d = self
                .pair
                .borrow()
                .as_ref()
                .map(ComponentHandle::clone_strong);
            let Some(d) = d else {
                println!("測試：沒有開著的配對到行");
                return true;
            };
            if let Some(v) = rest
                .strip_prefix("target:")
                .and_then(|v| v.parse::<i32>().ok())
            {
                d.set_target_index(v);
                d.invoke_changed();
            } else {
                match rest {
                    "apply" => {
                        d.invoke_apply();
                        println!("測試：配對到行 已套用");
                        return true;
                    }
                    "cancel" => {
                        d.invoke_cancel();
                        println!("測試：配對到行 已取消");
                        return true;
                    }
                    "dump" => {}
                    _ => {
                        println!("測試：配對到行看不懂 {cmd}");
                        return true;
                    }
                }
            }
            let i = usize::try_from(d.get_target_index()).unwrap_or(0);
            println!(
                "測試：配對到行 選了 {}／{} 項「{}」、說明「{}」（套用：{}）",
                i,
                d.get_lines().row_count(),
                d.get_lines().row_data(i).unwrap_or_default(),
                d.get_note(),
                d.get_can_apply()
            );
            return true;
        }
        if let Some(rest) = cmd.strip_prefix("trackDelete.") {
            let d = self
                .del
                .borrow()
                .as_ref()
                .map(ComponentHandle::clone_strong);
            let Some(d) = d else {
                println!("測試：沒有開著的刪除確認");
                return true;
            };
            match rest {
                "remove" => {
                    d.invoke_remove();
                    println!("測試：刪除確認 已刪除");
                }
                "cancel" => {
                    d.invoke_cancel();
                    println!("測試：刪除確認 已取消");
                }
                "dump" => println!(
                    "測試：刪除確認「{}」 說明「{}」、按鈕「{}」",
                    d.get_text().title,
                    d.get_message(),
                    d.get_ok()
                ),
                _ => println!("測試：刪除確認看不懂 {cmd}"),
            }
            return true;
        }
        let Some(rest) = cmd.strip_prefix("track.") else {
            return false;
        };
        let d = self
            .dlg
            .borrow()
            .as_ref()
            .map(ComponentHandle::clone_strong);
        let Some(d) = d else {
            println!("測試：沒有開著的軌對話框");
            return true;
        };
        let number = |v: &str| v.parse::<i32>().ok();
        if let Some(v) = rest.strip_prefix("name:") {
            d.set_name(v.into());
            d.invoke_edited();
        } else if let Some(v) = rest.strip_prefix("lang:") {
            d.set_lang(v.into());
            d.invoke_edited();
        } else if let Some(v) = rest.strip_prefix("role:").and_then(number) {
            d.set_role_index(v);
            d.invoke_edited();
        } else if let Some(v) = rest.strip_prefix("scheme:") {
            // 數字＝選第幾個候選（1 起）；其餘＝直接打的字
            let text = v
                .parse::<usize>()
                .ok()
                .and_then(|n| SCHEMES.get(n.wrapping_sub(1)))
                .map_or_else(|| v.to_string(), |s| (*s).to_string());
            d.set_scheme(text.into());
            d.invoke_edited();
        } else if let Some(v) = rest.strip_prefix("part:").and_then(number) {
            d.set_part_index(v);
            d.invoke_edited();
        } else if let Some(v) = rest.strip_prefix("order:").and_then(number) {
            d.set_order(v);
            d.invoke_edited();
        } else {
            match rest {
                "apply" => {
                    d.invoke_apply();
                    println!("測試：軌對話框 已套用");
                    return true;
                }
                "cancel" => {
                    d.invoke_cancel();
                    println!("測試：軌對話框 已取消");
                    return true;
                }
                "dump" => {}
                _ => {
                    println!("測試：軌對話框看不懂 {cmd}");
                    return true;
                }
            }
        }
        println!(
            "測試：軌對話框「{}」 名稱「{}」、語言「{}」、種類 {}／{}（可改 {}）、拼寫「{}」（顯示 {}）、聲部 {}、排序 {}／{}（顯示 {}）、警示「{}」（套用：{}）",
            d.get_text().title,
            d.get_name(),
            d.get_lang(),
            d.get_role_index(),
            d.get_roles().row_count(),
            d.get_role_enabled(),
            d.get_scheme(),
            d.get_show_scheme(),
            d.get_part_index(),
            d.get_order(),
            d.get_order_max(),
            d.get_show_order(),
            d.get_warn(),
            d.get_can_apply()
        );
        true
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use karastella_core::edit::open::{OpenRequest, open_lyrics};
    use karastella_core::edit::selection::{Selection, Station};
    use karastella_core::plugins::host::{Host as Readers, NoCalls};

    fn session(text: &str) -> Session {
        let calls = NoCalls;
        let host = Readers::new(std::iter::empty(), &calls);
        let opened = open_lyrics(
            &host,
            &karastella_core::settings::Settings::default(),
            &OpenRequest {
                bytes: text.as_bytes().to_vec(),
                ext: "lrc".into(),
                ..OpenRequest::default()
            },
        )
        .unwrap();
        Session::from_opened(opened, text.as_bytes().to_vec())
    }

    fn spec(role: TrackRole) -> TrackSpec {
        TrackSpec {
            role,
            name: None,
            lang: None,
            scheme: None,
            default_part: None,
            order: None,
        }
    }

    #[test]
    fn adding_starts_from_the_menu_role_and_puts_the_track_last() {
        let v = View::new(true, &spec(TrackRole::Translation), 2);
        assert!(
            v.role_enabled(),
            "新增時從選單的種類開始、可以換（Qt 版同）"
        );
        assert_eq!(v.role(), TrackRole::Translation);
        assert_eq!(
            (v.order, v.order_max),
            (3, 3),
            "預設排在非主軌的最後（PV-38）"
        );
        assert!(v.show_order() && !v.show_scheme());
        assert_eq!(v.spec().order, Some(2), "交回核心的是 0 起的位置");
    }

    #[test]
    fn main_track_has_no_order_row_and_a_fixed_role() {
        let v = View::new(false, &spec(TrackRole::Main), 1);
        assert_eq!(v.roles, vec![TrackRole::Main]);
        assert!(!v.role_enabled() && !v.show_order());
        assert_eq!(v.spec().order, None);
    }

    #[test]
    fn scheme_row_only_for_romanization_and_keeps_an_unlisted_value() {
        let mut s = spec(TrackRole::Romanization);
        s.scheme = Some("wadegiles".into());
        let mut v = View::new(false, &s, 1);
        assert!(v.show_scheme());
        assert_eq!(v.schemes.len(), SCHEMES.len(), "候選四種、不含「不指定」");
        assert_eq!(
            v.scheme, "wadegiles",
            "原本的值照樣在框裡（可以打清單以外的值）"
        );
        assert_eq!(v.spec().scheme.as_deref(), Some("wadegiles"));
        // 換成翻譯：拼寫系統那一列不見，也不會交回核心
        v.role_index = ROLES
            .iter()
            .position(|r| *r == TrackRole::Translation)
            .unwrap();
        assert!(!v.show_scheme());
        assert_eq!(v.spec().scheme, None);
        v.role_index = ROLES
            .iter()
            .position(|r| *r == TrackRole::Romanization)
            .unwrap();
        // 空白＝沒有拼寫系統
        v.scheme = "  ".into();
        assert_eq!(v.spec().scheme, None);
    }

    #[test]
    fn language_tag_is_checked_while_typing() {
        let mut v = View::new(true, &spec(TrackRole::Translation), 0);
        assert!(v.warn().is_empty() && v.can_apply(), "空的語言算沒填");
        for ok in ["ja", "zh-Hant", "en", "zh-Hant-TW"] {
            v.lang = ok.into();
            assert!(v.warn().is_empty(), "{ok} 是合法的語言標籤");
            assert_eq!(v.spec().lang.as_deref(), Some(ok));
        }
        for bad in ["j", "日本語", "zh_Hant", "zh-"] {
            v.lang = bad.into();
            assert!(!v.warn().is_empty() && !v.can_apply(), "{bad} 不是語言標籤");
        }
        // 前後的空白不算
        v.lang = "  ja  ".into();
        assert!(v.warn().is_empty());
        assert_eq!(v.spec().lang.as_deref(), Some("ja"));
    }

    #[test]
    fn name_and_part_go_back_to_the_core() {
        let mut v = View::new(true, &spec(TrackRole::Simultaneous), 0);
        v.name = "  ".into();
        assert_eq!(v.spec().name, None, "只有空白＝沒取名");
        v.name = " 和聲 ".into();
        assert_eq!(v.spec().name.as_deref(), Some("和聲"));
        v.part_index = PARTS
            .iter()
            .position(|p| *p == Some(Part::Backing))
            .unwrap();
        assert_eq!(v.spec().default_part, Some(Part::Backing));
        v.part_index = 0;
        assert_eq!(v.spec().default_part, None, "第一項是「無」");
    }

    #[test]
    fn settings_keeps_the_current_position() {
        let mut s = spec(TrackRole::Translation);
        s.order = Some(0);
        let v = View::new(false, &s, 3);
        assert_eq!((v.order, v.order_max), (1, 3), "軌設定不多一條");
    }

    #[test]
    fn commands_are_enabled_only_with_a_document_outside_tapping() {
        let main = Some(TrackRole::Main);
        let tr = Some(TrackRole::Translation);
        assert!(enabled("lyric.track.settings", true, false, main));
        assert!(!enabled("lyric.track.settings", false, false, main));
        assert!(!enabled("lyric.track.settings", true, true, main));
        assert!(!enabled("lyric.track.addTranslation", true, true, tr));
        // 刪除目前軌：主軌不能刪
        assert!(!enabled("lyric.track.delete", true, false, main));
        assert!(enabled("lyric.track.delete", true, false, tr));
        assert!(!enabled("lyric.track.delete", true, false, None));
        assert!(enabled("lyric.pairTo", true, false, tr));
        assert_eq!(
            role_of("lyric.track.addRomanization"),
            Some(TrackRole::Romanization)
        );
        assert_eq!(role_of("lyric.track.settings"), None);
    }

    #[test]
    fn move_refusals_and_orphan_choices() {
        for r in [
            MoveRefusal::ReadOnly,
            MoveRefusal::NoSelection,
            MoveRefusal::BadTarget,
            MoveRefusal::NothingToMove,
            MoveRefusal::BadSpec(TrackRefusal::BadLang),
            MoveRefusal::Stale,
        ] {
            assert!(!move_refusal_text(r).is_empty(), "{r:?} 要有說法");
        }
        // 新軌的設定不對時，照裡面那一層的說法（例如語言標籤）
        assert_eq!(
            move_refusal_text(MoveRefusal::BadSpec(TrackRefusal::BadLang)),
            refusal_text(TrackRefusal::BadLang)
        );
        let o = orphan_options();
        assert_eq!(o.len(), 2, "取消配對（預設）與刪除這一行");
        assert!(o.iter().all(|x| !x.is_empty()));
    }

    /// 一行主歌詞帶著翻譯與羅馬字：預覽裡每一列的下拉，對的是那一列寫的那一行。
    #[test]
    fn each_move_row_picks_for_the_line_it_shows() {
        let mut s = session(
            "[00:01.00]<00:01.00>あ<00:02.00>い<00:03.00>\n[00:05.00]<00:05.00>う<00:06.00>え<00:07.00>\n",
        );
        let (tr, _) = s.add_track(&spec(TrackRole::Translation)).unwrap();
        let (ro, _) = s.add_track(&spec(TrackRole::Romanization)).unwrap();
        let (sim, _) = s.add_track(&spec(TrackRole::Simultaneous)).unwrap();
        let (main, first) = {
            let m = s.document().main_track().unwrap();
            (m.id, m.lines[0].id)
        };
        let rules = crate::studio_seg::rules(None, None);
        s.add_pair_line(tr, first, "one", &rules).unwrap();
        s.add_pair_line(ro, first, "a i", &rules).unwrap();
        s.select(Selection::at(main, first, Station::Head));
        let line_in = |s: &Session, track| {
            let d = s.document();
            d.tracks.iter().find(|x| x.id == track).unwrap().lines[0].id
        };
        let (one, ai) = (line_in(&s, tr), line_in(&s, ro));
        // 同時歌詞軌留著讀音：兩列都是要選的
        let plan = s.move_plan(&MoveTarget::Track(sim), &[]).unwrap();
        let (rows, picks) = move_rows(&s, &plan);
        assert_eq!(picks, [Some(one), Some(ai)]);
        assert!(rows[0].place.contains("one") && rows[1].place.contains("a i"));
        // 第二列選刪除：只有羅馬字那一列寫刪除
        let plan = s
            .move_plan(&MoveTarget::Track(sim), &[picks[1].unwrap()])
            .unwrap();
        let (rows, _) = move_rows(&s, &plan);
        assert_eq!(
            rows.iter().map(|r| r.after.as_str()).collect::<Vec<_>>(),
            ["不配對", "（刪除）"]
        );
    }

    #[test]
    fn moving_needs_a_selection() {
        let tr = Some(TrackRole::Translation);
        assert!(enabled("lyric.moveToTrack.new", true, false, tr));
        assert!(enabled(
            "lyric.moveToTrack.new",
            true,
            false,
            Some(TrackRole::Main)
        ));
        assert!(!enabled("lyric.moveToTrack.new", true, false, None));
        assert!(
            !enabled("lyric.moveToTrack.new", true, true, tr),
            "打點模式中不做"
        );
    }

    #[test]
    fn pair_note_only_when_someone_loses_the_pair() {
        assert!(pair_note(None).is_empty(), "沒有人被改成不配對時不寫說明");
        assert!(pair_note(Some(2)).contains('2'));
    }

    #[test]
    fn pairing_needs_a_non_main_track() {
        let tr = Some(TrackRole::Translation);
        assert!(enabled("lyric.pairTo", true, false, tr));
        assert!(!enabled("lyric.pairTo", true, false, Some(TrackRole::Main)));
        assert!(!enabled("lyric.pairTo", true, true, tr), "打點模式中不做");
    }

    #[test]
    fn skip_reasons_read_plainly() {
        assert_eq!(follow_skip_text("no_pair"), "沒有配對：不改");
        assert_eq!(follow_skip_text("no_main_head"), "配對的主行沒有行頭：不改");
        assert_eq!(follow_skip_text("別的"), "別的", "沒見過的原因照原樣寫出來");
    }

    #[test]
    fn long_lines_are_cut_short() {
        assert_eq!(short("あいうえお", 24), "あいうえお");
        let long: String = std::iter::repeat_n('あ', 50).collect();
        let cut = short(&long, 24);
        assert_eq!(cut.chars().count(), 25, "截短成 24 個字加一個刪節號");
        assert!(cut.ends_with('…'));
    }

    #[test]
    fn realign_and_follow_refusals_all_have_a_sentence() {
        for r in [
            RealignRefusal::ReadOnly,
            RealignRefusal::NoSelection,
            RealignRefusal::MainTrack,
            RealignRefusal::Unchanged,
            RealignRefusal::Stale,
        ] {
            assert!(!realign_refusal_text(r).is_empty(), "{r:?} 要有說法");
        }
        for r in [
            FollowRefusal::ReadOnly,
            FollowRefusal::NoSelection,
            FollowRefusal::NotTranslation,
            FollowRefusal::Unchanged,
            FollowRefusal::Stale,
        ] {
            assert!(!follow_refusal_text(r).is_empty(), "{r:?} 要有說法");
        }
    }

    #[test]
    fn realign_is_for_non_main_tracks_and_follow_only_for_translations() {
        let (main, tr, sim) = (
            Some(TrackRole::Main),
            Some(TrackRole::Translation),
            Some(TrackRole::Simultaneous),
        );
        assert!(!enabled("lyric.track.realign", true, false, main));
        assert!(enabled("lyric.track.realign", true, false, sim));
        assert!(enabled("lyric.track.realign", true, false, tr));
        assert!(enabled("lyric.track.followMain", true, false, tr));
        assert!(
            !enabled("lyric.track.followMain", true, false, sim),
            "同時歌詞軌不做（時間是它自己的）"
        );
        assert!(!enabled("lyric.track.followMain", true, false, main));
        assert!(
            !enabled("lyric.track.realign", true, true, tr),
            "打點模式中不做"
        );
    }

    #[test]
    fn delete_confirmation_says_what_goes_with_it() {
        let info = DeleteInfo {
            track: Id::new(7).unwrap(),
            index: 1,
            lines: 12,
            timed_lines: 8,
            times: 23,
        };
        let (message, ok) = delete_texts("譯", &info);
        assert!(message.contains("12") && message.contains('8') && message.contains("譯"));
        assert!(ok.contains("23"), "按鈕寫明會跟著不見的時間個數");
        let none = DeleteInfo { times: 0, ..info };
        assert!(
            !delete_texts("譯", &none).1.contains('0'),
            "沒有時間時按鈕只寫「刪除」"
        );
    }

    #[test]
    fn every_refusal_has_a_sentence() {
        for r in [
            TrackRefusal::ReadOnly,
            TrackRefusal::NoSelection,
            TrackRefusal::MainTrack,
            TrackRefusal::NotOneLine,
            TrackRefusal::BadTarget,
            TrackRefusal::BadLang,
            TrackRefusal::AlreadyPaired,
            TrackRefusal::Unchanged,
            TrackRefusal::Stale,
        ] {
            assert!(!refusal_text(r).is_empty(), "{r:?} 要有說法");
        }
        for role in [
            TrackRole::Main,
            TrackRole::Translation,
            TrackRole::Romanization,
            TrackRole::Simultaneous,
        ] {
            assert!(!role_text(role).is_empty());
        }
        for p in PARTS {
            assert!(!part_text(p).is_empty());
        }
    }
}
