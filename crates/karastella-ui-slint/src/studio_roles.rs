//! 指定每組的角色（暫定 PV-167；「工具 ▸ 慣例 ▸ 指定每組的角色…」與提示列的「角色不對？」；Qt 版
//! `apps/karastella_studio/roles.py` 與 `recognition.py` 的 `assign_roles`）。
//! 畫面是 `ui/recog.slint` 的 `StudioRolesDialog`。
//!
//! - 組：主軌裡同時開始、排在一起的行（兩行以上；核心 `role_groups`）。第 1 行固定是原文（假名行要掛在它上面）。
//! - 流程：先還原開檔時的辨識（能還原的；一個復原步驟）→ 對話框列前三組、每個位置選一種角色 → 套用（核心
//!   `roles_plan`＋`convention_commit`；一個復原步驟）。取消時把還原那一步退回去。
//! - 翻譯、羅馬字、同時歌詞各建一條新的軌（同一種只建一條）。指定的角色記進這首記住的設定（主視窗交進來的 [`Forget`]）。

use std::cell::RefCell;
use std::rc::Rc;

use karastella_core::edit::session::{ConventionRefusal, RecognitionStatus, Session};
use karastella_core::edit::songrecord::GroupRole;
use karastella_core::ir::Id;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::studio_recog::{Forget, Host};
use crate::studio_transform::plain;

fn t(s: &str) -> String {
    plain(crate::tc("Roles", "", s))
}

fn tr(s: &str) -> String {
    plain(crate::tc("Recognition", "", s))
}

/// 角色（下拉的順序）：原文、假名行、翻譯、羅馬字、同時歌詞。
pub const ROLES: [GroupRole; 5] = [
    GroupRole::Main,
    GroupRole::Kana,
    GroupRole::Translation,
    GroupRole::Romanization,
    GroupRole::Simultaneous,
];
/// 每個位置預設的角色（第 1 行固定原文；三行式＝原文＋假名＋翻譯）。
const DEFAULTS: [usize; 3] = [0, 1, 2];
/// 列出的組數、每組最多幾行。
const SHOWN: usize = 3;
const MAX_LINES: usize = 6;

/// 角色的名稱（Qt 版 `role_text`）。
#[must_use]
pub fn role_text(r: GroupRole) -> String {
    t(match r {
        GroupRole::Main => "原文（留在主軌）",
        GroupRole::Kana => "假名行",
        GroupRole::Translation => "翻譯",
        GroupRole::Romanization => "羅馬字",
        GroupRole::Simultaneous => "同時歌詞",
    })
}

/// 照 `roles` 會離開主軌的行數：每組第 2 行起，角色不是原文的行（Qt 版 `changed_lines`）。
#[must_use]
pub fn changed_lines(groups: &[Vec<Id>], roles: &[GroupRole]) -> usize {
    groups
        .iter()
        .map(|g| {
            (1..g.len().min(roles.len()))
                .filter(|&p| roles[p] != GroupRole::Main)
                .count()
        })
        .sum()
}

/// 歌詞表上的行號。
fn number_of(s: &Session, line: Id) -> Option<String> {
    (0..s.row_count())
        .filter_map(|i| s.row_view(i))
        .find(|v| v.line == line && v.kind != karastella_core::edit::groups::RowKind::Reading)
        .map(|v| v.number.to_string())
}

/// 做不了的原因（Qt 版 `_choice_refusal`）。
fn refusal(s: &Session, r: ConventionRefusal) -> String {
    match r {
        ConventionRefusal::NoneChosen => tr("已全部取消勾選，未套用。"),
        ConventionRefusal::Choice(line, why) => {
            let n = number_of(s, line).unwrap_or_else(|| "—".into());
            let text = match why {
                "kana_has_reading" => {
                    tr("第 {0} 行的主行已有讀音或假名行，無法再作為假名行；未套用。")
                }
                "kana_no_host" => tr("第 {0} 行之前找不到同時開始的主行，無法作為假名行；未套用。"),
                "move_failed" => tr("第 {0} 行無法移至選取的軌；未套用。"),
                _ => tr("第 {0} 行已不存在；未套用。"),
            };
            text.replace("{0}", &n)
        }
        ConventionRefusal::ReadOnly => tr("此文件僅供檢視，無法修改。"),
        _ => tr("文件已變更，請重新執行。"),
    }
}

/// 開著的指定角色對話框。
pub struct Dialog {
    pub dlg: crate::StudioRolesDialog,
    /// 每個位置選的角色（`ROLES` 的索引）
    pub picked: Rc<RefCell<Vec<usize>>>,
}

impl Dialog {
    /// 測試用：`roles.pick:<位置>=<角色>`、`roles.apply`、`roles.cancel`、`roles.dump`。
    pub fn test_command(&self, cmd: &str) -> bool {
        if let Some(v) = cmd.strip_prefix("roles.pick:") {
            let (p, r) = v.split_once('=').unwrap_or((v, "0"));
            self.dlg
                .invoke_role_picked(p.parse().unwrap_or(-1), r.parse().unwrap_or(0));
        } else if cmd == "roles.apply" {
            self.dlg.invoke_apply();
        } else if cmd == "roles.cancel" {
            self.dlg.invoke_cancel();
        } else if cmd == "roles.dump" {
            use slint::Model;
            println!("測試：指定角色 「{}」", self.dlg.get_text().intro);
            for r in self.dlg.get_rows().iter() {
                println!(
                    "測試：指定角色 {}｜{}｜{}｜{}",
                    r.label,
                    r.cells.iter().collect::<Vec<_>>().join("／"),
                    r.role_index,
                    if r.enabled { "可選" } else { "固定" }
                );
            }
        } else {
            return false;
        }
        true
    }
}

/// 打開指定角色（先還原開檔時的辨識）。主軌裡沒有同時開始的行時退回還原、寫在狀態列、回 None。
pub fn open(host: &Host, forget: Option<Forget>) -> Option<Rc<Dialog>> {
    // 1. 先還原開檔時的辨識（能還原的；一個復原步驟）
    let mut reverted = false;
    let mut groups: Vec<Vec<Id>> = Vec::new();
    let mut texts: Vec<Vec<String>> = Vec::new();
    (host.with_session)(&mut |s: &mut Session| {
        if s.recognition_status() == RecognitionStatus::Ready
            && let Ok(p) = s.revert_all_plan()
            && s.revert_commit(p.revision).is_ok()
        {
            reverted = true;
        }
        groups = s.role_groups();
        let doc = s.document();
        let text_of = |id: Id| -> String {
            doc.tracks
                .iter()
                .find_map(|t| t.lines.iter().find(|l| l.id == id))
                .map(|l| {
                    if l.words.is_empty() {
                        l.raw.clone().unwrap_or_default()
                    } else {
                        l.words.iter().map(|w| w.text.as_str()).collect()
                    }
                })
                .unwrap_or_default()
        };
        texts = groups
            .iter()
            .take(SHOWN)
            .map(|g| g.iter().map(|&id| text_of(id)).collect())
            .collect();
    });
    if reverted {
        (host.changed)();
    }
    let undo = {
        let host = host.clone();
        move || {
            if reverted {
                (host.with_session)(&mut |s: &mut Session| {
                    let _ = s.undo();
                });
                (host.changed)();
            }
        }
    };
    if groups.is_empty() {
        undo();
        (host.status)(&tr("主軌中沒有同時開始的行，不需指定角色。"));
        return None;
    }
    // 2. 對話框：列前三組，每個位置一個角色下拉
    let n = texts.iter().map(Vec::len).max().unwrap_or(0).min(MAX_LINES);
    let picked: Vec<usize> = (0..n)
        .map(|p| DEFAULTS.get(p).copied().unwrap_or(0))
        .collect();
    let ss = |v: Vec<String>| {
        ModelRc::new(VecModel::from(
            v.into_iter().map(SharedString::from).collect::<Vec<_>>(),
        ))
    };
    let dlg = crate::StudioRolesDialog::new().ok()?;
    let rows: Vec<crate::RolesRow> = (0..n)
        .map(|p| crate::RolesRow {
            label: t("第 {0} 行").replace("{0}", &(p + 1).to_string()).into(),
            cells: ss(texts
                .iter()
                .map(|g| g.get(p).cloned().unwrap_or_else(|| "—".into()))
                .collect()),
            role_index: i32::try_from(picked[p]).unwrap_or(0),
            enabled: p > 0,
        })
        .collect();
    dlg.set_rows(ModelRc::new(VecModel::from(rows)));
    let mut heads: Vec<String> = (1..=texts.len())
        .map(|k| t("第 {0} 組").replace("{0}", &k.to_string()))
        .collect();
    heads.push(t("角色"));
    dlg.set_text(crate::RolesText {
        title: t("指定每組的角色").into(),
        intro: t("同時開始的行視為一組（此曲共 {0} 組）。請參照下方前幾組，指定每組第幾行的類別，將套用至整首。")
            .replace("{0}", &groups.len().to_string())
            .into(),
        note: t("會先還原開檔時的自動分軌；翻譯、羅馬字、同時歌詞各建一條新的軌。").into(),
        heads: ss(heads),
        roles: ss(ROLES.iter().map(|r| role_text(*r)).collect()),
        apply: t("套用").into(),
        cancel: t("取消").into(),
    });
    let d = Rc::new(Dialog {
        dlg,
        picked: Rc::new(RefCell::new(picked)),
    });
    let pk = d.picked.clone();
    let w = d.dlg.as_weak();
    d.dlg.on_role_picked(move |p, r| {
        let (Ok(p), Ok(r)) = (usize::try_from(p), usize::try_from(r)) else {
            return;
        };
        // 第 1 行固定原文
        if p == 0 || r >= ROLES.len() {
            return;
        }
        if let Some(x) = pk.borrow_mut().get_mut(p) {
            *x = r;
        }
        if let Some(dlg) = w.upgrade() {
            use slint::Model;
            let rows = dlg.get_rows();
            if let Some(mut row) = rows.row_data(p) {
                row.role_index = i32::try_from(r).unwrap_or(0);
                rows.set_row_data(p, row);
            }
        }
    });
    // 取消：退回還原那一步
    let undo = Rc::new(undo);
    let (w, u) = (d.dlg.as_weak(), undo.clone());
    d.dlg.on_cancel(move || {
        if let Some(x) = w.upgrade() {
            let _ = crate::window_stack::hide(&x);
        }
        u();
    });
    // 3. 套用
    let (w, host2, pk) = (d.dlg.as_weak(), host.clone(), d.picked.clone());
    d.dlg.on_apply(move || {
        if let Some(x) = w.upgrade() {
            let _ = crate::window_stack::hide(&x);
        }
        let roles: Vec<GroupRole> = pk.borrow().iter().map(|&i| ROLES[i]).collect();
        apply(&host2, forget.as_ref(), &groups, &roles);
    });
    let _ = crate::window_stack::show(&d.dlg);
    Some(d)
}

fn apply(host: &Host, forget: Option<&Forget>, groups: &[Vec<Id>], roles: &[GroupRole]) {
    let changed = changed_lines(groups, roles);
    if changed == 0 {
        (host.status)(&tr("每一行均留在主軌，無需變更。"));
        return;
    }
    let mut out = None;
    (host.with_session)(&mut |s: &mut Session| {
        out = Some(
            s.roles_plan(roles)
                .and_then(|p| s.convention_commit(p.revision))
                .map(|_| ())
                .map_err(|e| refusal(s, e)),
        );
    });
    match out {
        Some(Ok(())) => {
            (host.changed)();
            // 指定的角色記進這首記住的設定（下次開同一首照它重新分軌）
            if let Some(f) = forget {
                let mut r = None;
                (host.with_session)(&mut |s: &mut Session| r = Some(f(s)));
                if let Some(Err(e)) = r {
                    (host.status)(&e);
                    return;
                }
            }
            (host.status)(
                &tr("已依指定的角色重新分軌：{0} 組、{1} 行。")
                    .replace("{0}", &groups.len().to_string())
                    .replace("{1}", &changed.to_string()),
            );
        }
        Some(Err(e)) => (host.status)(&e),
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changed_lines_skip_the_first_line_and_main() {
        let id = |n: u32| Id::new(n).expect("非零");
        let groups = vec![vec![id(1), id(2), id(3)], vec![id(4), id(5)]];
        let roles = [GroupRole::Main, GroupRole::Kana, GroupRole::Translation];
        assert_eq!(changed_lines(&groups, &roles), 3);
        let roles = [GroupRole::Main, GroupRole::Main, GroupRole::Translation];
        assert_eq!(changed_lines(&groups, &roles), 1);
        assert_eq!(role_text(GroupRole::Kana), "假名行");
    }
}
