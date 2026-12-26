//! 不連續的多段選取（Qt 版 `apps/karastella_studio/multisel.py`）：
//! 歌詞表 Ctrl＋點選（單位、行號）、時間軸 Ctrl＋拖曳加一段或取消一段（核心 `add_segment`）；
//! 每段都畫選取色（歌詞表、時間軸的方塊與波形上的範圍）；狀態列寫段數與行；Esc 回到一段；作用在選取上但核心沒有照段處理的
//! 指令在多段時停用（[`LOCKED`]，同 Qt 版；按了只在狀態列說明），回到一段恢復原本的狀態。

use std::cell::RefCell;

use karastella_core::edit::session::Session;

/// 多段時停用：作用在選取（或游標那一行）上、核心沒有照段處理的指令（Qt 版 `multisel.LOCKED` 同一份）。
pub const LOCKED: &[&str] = &[
    "edit.cut",
    "edit.copy",
    "edit.paste",
    "edit.delete",
    "lyric.editLine",
    "lyric.insertLine.above",
    "lyric.insertLine.below",
    "lyric.splitLine",
    "lyric.joinLine",
    "lyric.deleteLine",
    "lyric.pairTo",
    "lyric.moveToTrack.new",
    "lyric.seg.merge",
    "lyric.seg.mergePrev",
    "lyric.seg.split",
    "lyric.seg.resegLine",
    "lyric.seg.kanaMerge",
    "lyric.reading.ruby",
    "lyric.reading.twoLine",
    "lyric.reading.kanaTiming",
    "lyric.reading.autoAlign",
    "lyric.reading.auto",
    "lyric.reading.clearTimes",
    "lyric.track.realign",
    "lyric.track.followMain",
    "tag.setToPlayhead",
    "tag.setTime",
    "tag.distribute",
    "tag.fill.selection",
    "tag.fixDupZero",
    "tag.fixOrder",
    "tag.alignLineHead",
    "tag.fixEndOverlap",
    "tag.nudge.plus50",
    "tag.nudge.minus50",
    "tag.nudge.plus100",
    "tag.nudge.minus100",
    "tag.nudge.plus10",
    "tag.nudge.minus10",
    "tag.nudge.plus1",
    "tag.nudge.minus1",
    "tag.groupShift.plus50",
    "tag.groupShift.minus50",
    "tag.groupShift.plus10",
    "tag.groupShift.minus10",
    "tag.groupShift.plus100",
    "tag.groupShift.minus100",
    "play.selection",
    "play.toSelection",
    "play.loop.selection",
];

fn t(src: &str) -> String {
    crate::tc("MultiSelect", "", src)
}

/// 多段時的說明（Qt 版 `describe`）：（段數, 「第 1～2 行、第 5～6 行」, 共幾行）；一段時 None。
#[must_use]
pub fn describe(s: &Session) -> Option<(usize, String, usize)> {
    if s.segment_count() <= 1 {
        return None;
    }
    let (_, spans) = s.segment_spans()?;
    let mut parts = Vec::new();
    let mut total = 0;
    for seg in &spans {
        let numbers: Vec<usize> = seg
            .iter()
            .filter_map(|(line, _)| s.row_of_line(*line).and_then(|r| s.row_view(r)))
            .map(|v| v.number)
            .collect();
        let (Some(lo), Some(hi)) = (numbers.iter().min(), numbers.iter().max()) else {
            continue;
        };
        total += numbers.len();
        parts.push(if lo == hi {
            t("第 {0} 行").replace("{0}", &lo.to_string())
        } else {
            t("第 {0}～{1} 行")
                .replace("{0}", &lo.to_string())
                .replace("{1}", &hi.to_string())
        });
    }
    Some((spans.len(), parts.join("、"), total))
}

/// 狀態列：「選取 2 段，共 4 行（第 1～2 行、第 5～6 行；Ctrl＋點選加選或取消一段、Esc 回到一段）」。
#[must_use]
pub fn status_text(info: &(usize, String, usize)) -> String {
    // 觸控沒有 Ctrl、Esc：加一段與取消在歌詞表下面那一列
    let text = if crate::window_stack::single() {
        t("選取 {0} 段，共 {1} 行（{2}）")
    } else {
        t("選取 {0} 段，共 {1} 行（{2}；Ctrl＋點選加選或取消一段、Esc 回到一段）")
    };
    text.replace("{0}", &info.0.to_string())
        .replace("{1}", &info.2.to_string())
        .replace("{2}", &info.1)
}

/// 停用指令時滑過或按到的說明。
#[must_use]
pub fn locked_text() -> String {
    t("這個指令只作用在一段：按 Esc 回到一段再用。")
}

/// 整段平移、比例縮放的對話框多段時加的說明（Qt 版 transform.py 同兩句）。
#[must_use]
pub fn transform_note(info: &(usize, String, usize), scale: bool) -> String {
    let tt = |x: &str| crate::tc("Transform", "", x);
    let how = if scale {
        tt("每一段各以該段最早的時間為固定點縮放；未選取的行不變更。")
    } else {
        tt("每一段平移相同的量；未選取的行不變更。")
    };
    format!(
        "{}\n{how}",
        tt("選取的 {0} 段——{1}（共 {2} 行）")
            .replace("{0}", &info.0.to_string())
            .replace("{1}", &info.1)
            .replace("{2}", &info.2.to_string())
    )
}

/// 多段期間的狀態列說明；停用的指令由 [`crate::studio_menus::Block::Segments`] 管。
#[derive(Default)]
pub struct Lock {
    /// 上一次在狀態列寫的說明（段數或行變了才重寫，不蓋掉別的指令的結果）
    said: RefCell<Option<(usize, String, usize)>>,
}

impl Lock {
    /// 照目前的段數停用或恢復 [`LOCKED`]；說明變了回傳要寫在狀態列的字。回到一段時，狀態列（`now`）還是多段的說明就清掉。
    pub fn refresh(
        &self,
        cmds: &crate::studio_menus::Commands,
        info: Option<(usize, String, usize)>,
        now: &str,
    ) -> Option<String> {
        cmds.block(crate::studio_menus::Block::Segments, info.is_some(), |id| {
            LOCKED.contains(&id)
        });
        match info {
            Some(info) => {
                let changed = self.said.borrow().as_ref() != Some(&info);
                let text = changed.then(|| status_text(&info));
                *self.said.borrow_mut() = Some(info);
                text
            }
            None => {
                let said = self.said.borrow_mut().take();
                said.filter(|i| status_text(i) == now)
                    .map(|_| String::new())
            }
        }
    }

    /// 現在是不是多段（指令入口的防線用：別的模組在多段期間把它打開也不做）。
    #[must_use]
    pub fn active(&self) -> bool {
        self.said.borrow().is_some()
    }
}
