//! Studio Rust 版的右鍵選單（studio-ui §3.2 的 S1～S27；gui-style：右鍵選單必做，和選單列共用同一組指令）。
//! 資料在 `studio_context_data.rs`，由 `tools/gen_studio_context.py` 從 Qt 版建右鍵選單的地方產生
//! （同一份來源；`apps/tests/test_rust_context.py` 比對有沒有過期，並用真的 Qt 主視窗逐區比對項目）。
//!
//! - 只存結構：指令 ID、子選單 ID（照選單列 `studio_menus` 的子選單）、分隔線、條件。文字照指令表（`studio_menus::text_of`、
//!   情境 `Menu`）；只在右鍵出現、不在指令表的子選單與動作（`LocalMenu`、`LocalAction`）帶情境與繁中原文，照 Qt 的 .ts 翻。
//! - [`items`] 照區與目前的狀態（哪些 `Cond` 成立）給要顯示的項目：沒登記（Rust 版還沒做）的指令與子選單略過；
//!   分隔線照選單列的規則（開頭、結尾、連續的不畫）。
//! - 鍵盤：Menu 鍵、Shift+F10 對目前選取叫出同一份（studio-ui §3.1）——由畫面那一側處理。

/// 只在某些狀態出現的項目的條件。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cond {
    /// 一律出現。
    Always,
    /// 這一行的假名對不上原文：最上面多「自動對齊假名」。
    KanaMisaligned,
    /// 這一行讀進來已切好、和切分規則不同，而且**不是**假名對不上的行：最上面多「依規則重切本行…」。
    SegDiffers,
    /// 後面接著未編標籤的停留字元（S2 的「停留字元補完 ▸」）。
    Fillable,
    /// 音檔遺失（「重新定位音訊…」）。
    AudioMissing,
    /// 按在時間軸的同時歌詞列（S24）。
    LaneSimultaneous,
    /// 按在時間軸的翻譯或羅馬字列（S24）。
    LaneTranslation,
    /// 按在時間軸的同時歌詞、翻譯或羅馬字列，而且那條軌有行（S24 的「軌 ▸」）：先選到那條軌上、點的位置附近的那一行
    /// （行頭在點的時間以前的最後一行；都在後面時第一行），軌的指令才作用在那條軌。
    LaneTrack,
    /// 翻譯面板選的是同時歌詞軌（S17）。
    TrackSimultaneous,
    /// 翻譯面板選的是翻譯或羅馬字軌（S17）。
    TrackTranslation,
    /// 按在狀態列的工作目錄欄（S22）。
    FieldWorkdir,
    /// 按在狀態列的輸出裝置欄（S22）。
    FieldDevice,
    /// 按在狀態列的診斷計數欄（S22）。
    FieldDiagnostics,
    /// 選到的診斷有快速修正（[`QUICK_FIX`] 的代碼、讀音時間的兩種、辨識的建議；S14）。
    HasQuickFix,
    /// 選到的診斷是提醒類（S14 的「此類提醒不再顯示」）。
    Reminder,
    /// 選到的是辨識的建議（S14 的「略過這一項」）。
    Recognize,
}

/// 只在右鍵出現、不在選單列的子選單（例：驗證的「快速修正 ▸」、屬性時間欄位的「微調 ▸」只放 ±10、±1）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalMenu {
    pub id: &'static str,
    /// 翻譯的情境與繁中原文（照 Qt 的 .ts）
    pub ctx: &'static str,
    pub text: &'static str,
    /// 固定的指令（`dynamic` 時由程式填，例：快速修正照診斷代碼查 [`QUICK_FIX`]）
    pub items: &'static [&'static str],
    pub dynamic: bool,
}

/// 只在右鍵出現、不是指令的動作（例：驗證的「複製」）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalAction {
    pub id: &'static str,
    pub ctx: &'static str,
    pub text: &'static str,
}

/// 右鍵選單的一格。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    /// 指令（指令表裡的 ID；文字、快捷鍵、勾選照選單列）。
    Cmd(&'static str),
    /// 選單列的子選單（`studio_menus` 的子選單 ID；內容和選單列同一份）。
    Sub(&'static str),
    /// 只在右鍵出現的子選單。
    Local(LocalMenu),
    /// 只在右鍵出現的動作。
    Action(LocalAction),
    Separator,
    /// 文字輸入元件的內建文字選單（復原、重做、剪下、複製、貼上、刪除、全選；S12、S13、S15、S16）。
    TextStandard,
    /// 各面板與工具列的顯示開關（Qt 的 `createPopupMenu`；S19、S20）。
    DockToggles,
}

/// 一格與它出現的條件。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry(pub Cond, pub Item);

/// 一區（studio-ui §3.2 的一列）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Area {
    /// S1～S27
    pub id: &'static str,
    /// 在哪裡按（繁中，給開發看；畫面不顯示）
    pub place: &'static str,
    pub entries: &'static [Entry],
}

include!("studio_context_data.rs");

/// 照編號找一區。
#[must_use]
pub fn area(id: &str) -> Option<&'static Area> {
    AREAS.iter().find(|a| a.id == id)
}

/// 快速修正的指令（照診斷代碼；S14）。
#[must_use]
pub fn quick_fix(code: &str) -> Option<&'static str> {
    QUICK_FIX
        .iter()
        .find(|(c, _)| *c == code)
        .map(|(_, id)| *id)
}

/// 這一區現在要顯示的項目：`on` 回答條件成立與否（`Cond::Always` 不會問），`known` 回答指令或子選單 ID 有沒有登記
/// （Rust 版還沒做的略過；`Local` 的固定指令全部沒登記、又不是程式填的，整個略過）。分隔線照選單列的規則：
/// 前面有東西、後面也有東西時才畫一條（開頭、結尾、連續的不畫）。沒有這一區時回空的。
#[must_use]
pub fn items(id: &str, on: impl Fn(Cond) -> bool, known: impl Fn(&str) -> bool) -> Vec<Item> {
    let Some(a) = area(id) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut pending = false;
    for Entry(cond, item) in a.entries {
        if *cond != Cond::Always && !on(*cond) {
            continue;
        }
        let shown = match item {
            Item::Separator => {
                pending = !out.is_empty();
                continue;
            }
            Item::Cmd(cid) | Item::Sub(cid) => known(cid),
            Item::Local(m) => m.dynamic || m.items.iter().any(|c| known(c)),
            Item::Action(_) | Item::TextStandard | Item::DockToggles => true,
        };
        if !shown {
            continue;
        }
        if pending {
            out.push(Item::Separator);
            pending = false;
        }
        out.push(*item);
    }
    out
}

#[cfg(test)]
mod tests {
    /// build.rs 產生的右鍵選單：文字框所在的三區前面是「復原、剪下…」六項（按在那一區的文字框上才出現、送回那一個框），
    /// 後面接本區自己的項目（studio-ui §3.2）。
    #[test]
    fn text_areas_have_the_standard_items_then_their_own() {
        let generated = include_str!(concat!(env!("OUT_DIR"), "/studio.slint"));
        for (id, own) in [
            ("S12", "tag.setToPlayhead"),
            ("S15", "lyric.applyText"),
            ("S16", "menu.lyric.reading"),
        ] {
            let body = generated
                .split(&format!("export component StudioCtx{id} "))
                .nth(1)
                .and_then(|x| x.split("export component ").next())
                .unwrap_or_else(|| panic!("沒有 {id}"));
            assert!(
                body.contains(&format!("TextOps.target == \"{id}\"")),
                "{id} 的文字項目沒有看按在哪一個框"
            );
            let last = body.find("TextOps.run(5)").expect("有「全選」");
            for k in 0..5 {
                assert!(
                    body.contains(&format!("TextOps.run({k})")),
                    "{id} 少了第 {k} 項"
                );
            }
            let mine = body
                .find(&format!("Menu|{own}\""))
                .unwrap_or_else(|| panic!("{id} 少了 {own}"));
            assert!(last < mine, "{id}：本區的項目要接在後面");
        }
    }

    /// build.rs 產生的右鍵選單：S20（右欄分頁列）有「檢視 ▸ 面板」的每一項與「工作區 ▸」（DockToggles 照選單列同一格）。
    #[test]
    fn s20_has_panel_toggles_and_workspace() {
        let generated = include_str!(concat!(env!("OUT_DIR"), "/studio.slint"));
        let s20 = generated
            .split("export component StudioCtxS20 ")
            .nth(1)
            .and_then(|x| x.split("export component ").next())
            .expect("有 S20");
        for id in [
            "view.panel.reading",
            "view.panel.translation",
            "view.panel.validation",
            "menu.view.workspace",
        ] {
            assert!(s20.contains(&format!("Menu|{id}\"")), "S20 少了 {id}");
        }
        // 傳輸控制列的開關：藏起來之後從這裡叫回來
        assert!(s20.contains("checked: StudioTransport.shown"));
    }
    use super::*;
    use crate::studio_menus::{menus, text_of};

    fn is_menu(id: &str) -> bool {
        menus().iter().any(|m| m.id == id)
    }

    #[test]
    fn every_area_is_listed_once_with_items() {
        let ids: Vec<&str> = AREAS.iter().map(|a| a.id).collect();
        let want: Vec<String> = (1..=27).map(|i| format!("S{i}")).collect();
        assert_eq!(ids, want.iter().map(String::as_str).collect::<Vec<_>>());
        for a in AREAS {
            assert!(
                a.entries.iter().any(|e| e.1 != Item::Separator),
                "{} 沒有項目",
                a.id
            );
        }
    }

    #[test]
    fn ids_are_in_the_command_table() {
        for a in AREAS {
            for Entry(_, item) in a.entries {
                match item {
                    Item::Cmd(id) => assert!(text_of(id).is_some(), "{}：指令表沒有 {id}", a.id),
                    Item::Sub(id) => assert!(is_menu(id), "{}：選單列沒有子選單 {id}", a.id),
                    Item::Local(m) => {
                        for id in m.items {
                            assert!(text_of(id).is_some(), "{}：指令表沒有 {id}", a.id);
                        }
                        assert!(!m.text.is_empty() && !m.ctx.is_empty());
                    }
                    Item::Action(x) => assert!(!x.text.is_empty() && !x.ctx.is_empty()),
                    _ => {}
                }
            }
        }
        for (_code, id) in QUICK_FIX {
            assert!(text_of(id).is_some(), "快速修正：指令表沒有 {id}");
        }
    }

    #[test]
    fn conditions_and_separators_follow_the_menubar_rules() {
        let all = |_: Cond| true;
        let none = |_: Cond| false;
        let every = |_: &str| true;
        // S1：沒有條件時最上面兩項不出現，開頭不留分隔線
        let s1 = items("S1", none, every);
        assert_eq!(s1[0], Item::Cmd("play.selection"));
        assert!(
            !s1.windows(2)
                .any(|w| w[0] == Item::Separator && w[1] == Item::Separator)
        );
        assert_ne!(s1.last(), Some(&Item::Separator));
        // 假名對不上：最上面「自動對齊假名」，接一條分隔線
        let s1 = items("S1", |c| c == Cond::KanaMisaligned, every);
        assert_eq!(
            &s1[..2],
            &[Item::Cmd("lyric.reading.autoAlign"), Item::Separator]
        );
        // S2：停留字元補完只在接著未編標籤的停留字元時
        assert!(!items("S2", none, every).contains(&Item::Sub("menu.tag.fill")));
        assert!(items("S2", |c| c == Cond::Fillable, every).contains(&Item::Sub("menu.tag.fill")));
        // S22：輸出裝置欄多「延遲校正…」「輸出裝置 ▸」，前面一條分隔線
        assert_eq!(
            items("S22", |c| c == Cond::FieldDevice, every),
            vec![
                Item::Sub("menu.view.statusFields"),
                Item::Separator,
                Item::Cmd("play.calibrate"),
                Item::Sub("menu.play.device"),
            ]
        );
        assert_eq!(
            items("S22", none, every),
            vec![Item::Sub("menu.view.statusFields")]
        );
        // 沒登記的指令略過；整段都沒登記時那一段的分隔線也不畫
        let s10 = items("S10", all, |id| id != "view.timeline.zoomSelection");
        assert!(!s10.contains(&Item::Cmd("view.timeline.zoomSelection")));
        assert!(
            !s10.windows(2)
                .any(|w| w[0] == Item::Separator && w[1] == Item::Separator)
        );
        // 程式填的子選單（快速修正）不看登記
        let s14 = items("S14", |c| c == Cond::HasQuickFix, |_| false);
        assert!(matches!(s14.first(), Some(Item::Local(m)) if m.id == "validation.quickFix"));
        assert!(items("nope", all, every).is_empty());
        assert_eq!(quick_fix("time.non_monotonic"), Some("tag.fixOrder"));
    }
}
