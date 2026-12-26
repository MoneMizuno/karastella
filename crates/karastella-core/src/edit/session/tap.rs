//! 打點引擎（tap-flow §2）：站序、游標、蓋章、跳轉後的落點、預捲的基準。
//!
//! - 打點模式的四種狀態（關閉、待命、打點中、擱置中）由畫面判斷（取決於焦點與播放狀態），這裡只知道「開著」
//!   與打點對象；游標就是 Session 的選取，編輯、復原之後不會兩份不一致。
//! - 時間由呼叫端給（綁定的入口第一個動作就讀音訊時鐘，之後才拿 Session 的鎖）。這裡是純邏輯，
//!   用固定的數值就能測（tap-flow §8 的「假時鐘」）。
//! - **游標在哪條軌，就打哪條軌**（tap-flow §2.1）：站只在游標所在的那一條軌上，依軌裡的順序（＝歌詞表的列序）。
//!   翻譯、羅馬字軌的行不是站。
//! - 站：行頭（1）每一行的行頭；逐字（2）每個單位的起點，每行最後多一站「行尾」（`end_stop`）。沒有單位的行只有行頭。
//!   讀音行（3）：只在假名行時間獨立的行，假名行上的每一站（[`crate::edit::actions::reading_stops`]），加上假名行的
//!   行尾；其他行游標跳過。蓋章只改假名行，永遠不改主行。
//!   假名（4，照全假名打點，tap-flow §2.7）：每一行假名行上的每一站（共用主行的行也有），加上行尾一站（`end_stop`）；
//!   每一站寫那一組（讀音與單位的開始，[`crate::edit::actions::kana_unit_of`]）；沒有假名站的行只停行尾。
//! - 蓋章照 tap-flow §2.3（和設定時間同一套站的規則，[`crate::edit::actions`]）：只動游標那一站（行頭與第一個單位
//!   同值或另一個沒時間時一起動）；比前一站早或同值照蓋、回報給畫面標示；每次蓋章一個復原步驟。

use super::Session;
use crate::edit::actions::{
    ReadingStop, Refusal, TimeAction, kana_stops, kana_unit_of, reading_stop_text, reading_stops,
};
use crate::edit::selection::{Selection, Station};
use crate::ir::{Id, Line, LineKind, TrackRole};

/// 打點對象（tap-flow §2.1 的 1／2）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TapTarget {
    /// 行頭（第 1 段）
    Line,
    /// 逐字（第 2 段）
    Word,
    /// 讀音行（只在假名行時間獨立的行）
    Reading,
    /// 假名（照全假名打點：一站同時寫讀音與單位；tap-flow §2.7）
    Kana,
}

/// 打點模式開著時的狀態。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TapState {
    pub target: TapTarget,
    /// 逐字時每行最後多停一站「行尾」（`tap.word_line_end_stop`）
    pub end_stop: bool,
    /// 游標在最後一站之後的「終點」：打點鍵不再蓋章，← 回到最後一站
    pub at_end: bool,
}

/// 不能循環目前行的原因（tap-flow §2.4、studio-ui §1.9）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoopRefusal {
    NoSelection,
    /// 翻譯、羅馬字列屬於「第一行之前」
    BeforeFirstLine,
    /// 行頭沒有時間（同時歌詞行是有效開始推不出來）
    NoStart,
}

/// 打點的方向鍵。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TapMove {
    Prev,
    Next,
    PrevLine,
    NextLine,
}

/// 打點不做的原因（畫面在狀態列照 tap-flow §7 說明）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TapRefusal {
    /// 打點模式沒開
    Off,
    /// 這份文件沒有可以打點的行
    NoStations,
    /// 點到翻譯或羅馬字軌的行（游標不動）
    NotStation,
    /// 讀音行打點：這一行的假名行時間不獨立（共用主行），沒有讀音行的站
    NotReadingLine,
    /// 游標在終點（已到最後）
    AtEnd,
    /// 時間的動作本身不做（去掉偏移後是負值、超出上限、只能檢視…）
    Time(Refusal),
}

/// 和相鄰的站比（tap-flow §2.3：只標示、不修正）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Ok,
    /// 比前一個有時間的站早
    Reverse,
    /// 和前一個有時間的站同值
    ZeroGap,
}

/// 一下蓋章的結果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamped {
    /// 蓋在哪一站
    pub at: Selection,
    /// 蓋進去的有效時間
    pub value: i64,
    /// 原本已有時間（覆寫）
    pub overwrote: bool,
    /// 行頭與第一個單位一起動了
    pub coupled: bool,
    pub order: Order,
    /// 游標前進了
    pub advanced: bool,
    /// 蓋完到了終點
    pub reached_end: bool,
    /// 值和原本一樣：沒有記復原步驟
    pub unchanged: bool,
    /// 這一下順便補了幾處停留字元（和這一下同一個復原步驟）
    pub filled: usize,
    /// 照全假名打點：這一段讀音比親文字早、或晚於之後的下一個時間（寫成 @Ruby 時會被夾住；tap-flow §2.7）
    pub reading_out: bool,
}

/// 「設定時間…」輸入到一半時的提示（dialogs §7；[`Session::set_time_note`]）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SetTimeNote {
    /// 套用時會一起改的另一站（行頭或第一個單位；tap-flow §2.3）
    pub coupled: Option<Station>,
    /// 和前一個有時間的位置比（早、同值）；照樣可以套用
    pub order: Order,
}

/// 游標那一站的預告（「將覆寫」；tap-flow §2.3、§7）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StationInfo {
    pub at: Selection,
    /// 這一站已有的有效時間（有時間＝蓋下去會覆寫）
    pub existing: Option<i64>,
    /// 蓋下去會連動的另一站（行頭或第一個單位；照全假名打點時是那個單位）
    pub coupled: Option<Station>,
    /// 照全假名打點：這一站也連同行頭（這一行的第一站，PV-9）
    pub with_head: bool,
    /// 照全假名打點：一起寫的那個單位原本的有效時間（「將覆寫」兩個原時間都寫；tap-flow §7）
    pub coupled_existing: Option<i64>,
    /// 照全假名打點停在沒有讀音的漢字上：只寫原文的開始（tap-flow §7）
    pub no_reading: bool,
}

impl Session {
    /// 打點模式開著時的狀態。
    pub fn tap(&self) -> Option<TapState> {
        self.tap
    }

    /// 進入打點模式（tap-flow §2.1）：游標從目前的選取開始——行 → 行頭（逐字時是第一個單位）、單位 → 那個單位；
    /// 選的是翻譯、羅馬字列時從它所屬的主歌詞行開始；沒有選取時是主歌詞軌的第一站。
    pub fn tap_enter(
        &mut self,
        target: TapTarget,
        end_stop: bool,
    ) -> Result<super::ChangeSet, TapRefusal> {
        // 選了一段：從範圍的第一站開始（tap-flow §2.1）
        if let Some(r) = self.range()
            && let Some(ti) = self.doc.tracks.iter().position(|t| t.id == r.track)
        {
            let line = self.doc.tracks[ti].lines[r.start.0].id;
            self.selection = Selection::at(r.track, line, Station::Unit(r.start.1));
        }
        self.selection.anchor = None;
        let start = self.tap_start_selection().ok_or(TapRefusal::NoStations)?;
        let before = self.tap;
        self.tap_touched.clear();
        self.tap = Some(TapState {
            target,
            end_stop,
            at_end: false,
        });
        let sel = self.normalize(start, target);
        // 讀音行：起點那一行不是站時，從這條軌的第一站開始（沒有站就不進入）
        let stations = self.tap_stations_at(sel).unwrap_or_default();
        self.selection = if stations.iter().any(|s| s.sel == sel) {
            sel
        } else if let Some(first) = stations.first() {
            first.sel
        } else {
            self.tap = before;
            return Err(TapRefusal::NoStations);
        };
        // 多段選取：打點只有一個游標，其他段留著的話，清除、復原會連它們一起
        self.clear_segments();
        Ok(self.change_set(Vec::new(), false))
    }

    pub fn tap_exit(&mut self) {
        self.tap = None;
    }

    /// 打點時每蓋一下就補停留字元（None＝不補）。
    pub fn tap_set_autofill(&mut self, o: Option<super::tidy::StallOptions>) {
        self.tap_fill = o;
    }

    /// 邊打點邊切（每按一下切一個字；按鍵暫定 Shift＋打點鍵，PV-136）：
    /// 逐字打點（對象 2）時，把游標那一格照切分規則的第一拍切出來、蓋這一拍，游標停在剩下的部分；切開與蓋章算同一步。
    /// 只有一拍、不是逐字打點、或切不了（例：讀音跨過切點要你選）時照一般的蓋章。
    pub fn tap_split_stamp(
        &mut self,
        eff: i64,
        advance: bool,
    ) -> Result<(super::ChangeSet, Stamped), TapRefusal> {
        let st = self.tap.ok_or(TapRefusal::Off)?;
        let here = self.selection;
        // 照全假名打點：切的是讀音（邊打樁邊蓋）
        if let (Some((tid, lid)), Station::Kana(k), false, TapTarget::Kana) =
            (here.line, here.station, st.at_end, st.target)
        {
            return self.tap_split_kana(eff, advance, tid, lid, k);
        }
        let (Some((tid, lid)), Station::Unit(i)) = (here.line, here.station) else {
            return self.tap_stamp(eff, advance);
        };
        if st.at_end || st.target != TapTarget::Word {
            return self.tap_stamp(eff, advance);
        }
        let Some((ti, li)) = self.locate(tid, lid) else {
            return self.tap_stamp(eff, advance);
        };
        let Some(w) = self.doc.tracks[ti].lines[li].words.get(i) else {
            return self.tap_stamp(eff, advance);
        };
        let rules = crate::segment::Rules::default();
        let parts = crate::segment::segment(&w.text, &rules);
        let Some(cut) = parts
            .first()
            .map(|r| r.end)
            .filter(|&c| c > 0 && c < w.text.len())
        else {
            return self.tap_stamp(eff, advance);
        };
        let split = self.seg_apply(
            super::seg::SegAction::Split {
                at: vec![cut],
                reading: None,
            },
            &rules,
        );
        if !matches!(split, Ok(Ok(_))) {
            // 要你選的（讀音跨過切點等）或切不了：只蓋章
            self.selection = here;
            return self.tap_stamp(eff, advance);
        }
        self.selection = here;
        let (cs, stamped) = self.tap_stamp(eff, advance)?;
        self.history.merge_last_two();
        Ok((cs, stamped))
    }

    /// 照全假名打點的 Shift＋打點鍵：游標那一站是讀音的一段（或還沒分段的讀音的一份）時，把它的第一拍切出來
    /// 再蓋——讀音還沒分段時打一根樁、已經分段時切開那一段；和蓋章併成一步復原。切不了（只有一拍、沒有讀音的字、一個單位
    /// 有好幾份讀音）時只蓋章。
    fn tap_split_kana(
        &mut self,
        eff: i64,
        advance: bool,
        tid: Id,
        lid: Id,
        k: usize,
    ) -> Result<(super::ChangeSet, Stamped), TapRefusal> {
        let here = self.selection;
        self.sync_stakes();
        let cut = self.locate(tid, lid).and_then(|(ti, li)| {
            let l = &self.doc.tracks[ti].lines[li];
            let stops = kana_stops(l);
            let wr = |s: &ReadingStop| match *s {
                ReadingStop::Segment { w, r, .. } | ReadingStop::Piece { w, r, .. } => Some((w, r)),
                _ => None,
            };
            let stop = *stops.get(k)?;
            let (w, r) = wr(&stop)?;
            if r != 0 || l.words.get(w)?.readings.len() != 1 {
                return None;
            }
            let text = reading_stop_text(l, stop);
            let n = text.chars().count();
            let first = crate::segment::segment(&text, &crate::segment::Rules::default())
                .first()
                .map(|p| text[..p.end].chars().count())
                .filter(|&m| m > 0 && m < n)?;
            let at: usize = stops[..k]
                .iter()
                .filter(|s| wr(s) == Some((w, r)))
                .map(|s| reading_stop_text(l, *s).chars().count())
                .sum();
            Some((w, at + first))
        });
        let Some((w, at)) = cut else {
            return self.tap_stamp(eff, advance);
        };
        if self.toggle_reading_stake(tid, lid, w, 0, at).is_err() {
            self.selection = here;
            return self.tap_stamp(eff, advance);
        }
        self.selection = here;
        let (cs, stamped) = self.tap_stamp(eff, advance)?;
        self.history.merge_last_two();
        Ok((cs, stamped))
    }

    /// 打點對象 3、4 遇到還沒分段的讀音：一份一站（`true`，預設）或照切分規則切成一拍一拍
    /// （`timing.kana_whole_reading`）。整個執行緒共用（核心的站序與蓋章一起照它）。
    pub fn tap_set_whole_readings(&mut self, on: bool) {
        crate::edit::actions::set_whole_readings(on);
        self.rebuild_rows();
    }

    /// 讀音切成一拍一拍時用的切分規則（`editor.segment_rules`；PV-160）：打點對象 3、4 的站序與打樁照它。
    pub fn set_segment_rules(&mut self, rules: crate::segment::Rules) {
        crate::edit::actions::set_piece_rules(rules);
        self.rebuild_rows();
    }

    /// 這一次打點蓋過幾行（離開打點時要不要列出能補的停留字元）。
    #[must_use]
    pub fn tap_touched(&self) -> usize {
        self.tap_touched.len()
    }

    /// 換打點對象：游標移到目前行的對應位置（tap-flow §1.2 的 1／2）。
    pub fn tap_set_target(&mut self, target: TapTarget) -> Result<super::ChangeSet, TapRefusal> {
        self.tap.ok_or(TapRefusal::Off)?;
        let sel = self.selection;
        if target == TapTarget::Reading && !self.has_reading_stops(sel) {
            // 目前行的假名行時間不獨立：按 3 沒有作用（tap-flow §1.2）
            return Err(TapRefusal::NotReadingLine);
        }
        if let Some(st) = self.tap.as_mut() {
            st.target = target;
            st.at_end = false;
        }
        self.selection = self.normalize(sel, target);
        Ok(self.change_set(Vec::new(), false))
    }

    /// 點選行或單位（tap-flow §2.1）：只移動游標、不蓋章；點另一條軌就換到那條軌；翻譯、羅馬字列不動。
    pub fn tap_click(&mut self, sel: Selection) -> Result<super::ChangeSet, TapRefusal> {
        let st = self.tap.ok_or(TapRefusal::Off)?;
        let (t, l) = sel.line.ok_or(TapRefusal::NotStation)?;
        let (ti, _) = self.locate(t, l).ok_or(TapRefusal::NotStation)?;
        if !is_tap_track(self.doc.tracks[ti].role) {
            return Err(TapRefusal::NotStation);
        }
        if st.target == TapTarget::Reading && !self.has_reading_stops(sel) {
            return Err(TapRefusal::NotReadingLine);
        }
        if let Some(s) = self.tap.as_mut() {
            s.at_end = false;
        }
        self.selection = self.normalize(sel, st.target);
        Ok(self.change_set(Vec::new(), false))
    }

    /// 「這一行重來」（quick-tap §1）：清掉這一行要重打的時間，一步復原。打點對象是行頭、逐字時清主行（行頭、各單位、行尾）；
    /// 讀音行只清讀音、不動主行；照全假名打點寫的是兩邊，兩邊都清。讀音原本切成好幾段的，清掉時間之後照樣切（記成樁）。
    /// 之後由呼叫端把游標點到第一站。
    /// 回變更集；這一行本來就沒有時間時 None。
    pub fn tap_restart_line(
        &mut self,
        track: Id,
        line: Id,
    ) -> Result<Option<super::ChangeSet>, TapRefusal> {
        let target = self.tap.ok_or(TapRefusal::Off)?.target;
        let at = |st| Selection::at(track, line, st);
        if target == TapTarget::Reading && !self.has_reading_stops(at(Station::Unit(0))) {
            return Err(TapRefusal::NotReadingLine);
        }
        let here = self.selection;
        self.clear_segments();
        let mut done: Option<super::ChangeSet> = None;
        if target != TapTarget::Reading {
            self.select(at(Station::Head));
            self.select_to(at(Station::End));
            let rules = crate::segment::Rules::default();
            done = match self.seg_apply(super::seg::SegAction::ClearRange, &rules) {
                Ok(Ok(cs)) => Some(cs),
                Ok(Err(plan)) => self.seg_commit(plan.revision).ok(),
                Err(_) => None,
            };
        }
        if matches!(target, TapTarget::Reading | TapTarget::Kana) {
            self.select(at(Station::Unit(0)));
            let cuts = self.reading_cuts(track, line);
            let before = self
                .locate(track, line)
                .map(|(t, l)| self.doc.tracks[t].lines[l].clone());
            if let Ok(plan) = self.reading_clear_times_plan()
                && let Ok(mut cs) = self.reading_commit(plan.revision)
            {
                if let Some(first) = done {
                    self.history.merge_last_two();
                    cs.reordered |= first.reordered;
                    let more = first.lines.into_iter().filter(|l| *l != line);
                    cs.lines.extend(more);
                }
                if let Some(b) = before {
                    self.keep_cuts_as_stakes(track, &b, &cuts);
                }
                done = Some(cs);
            }
        }
        if done.is_some() {
            // 復原時游標回到按「重來」之前的地方，不是停在清除的範圍尾
            self.history.amend_last(|s| s.before = here);
        }
        Ok(done)
    }

    /// 方向鍵（tap-flow §1.2）：←／→ 照站序，↑／↓ 同一條軌的上一行、下一行（不跳到別的軌）。
    pub fn tap_move(&mut self, dir: TapMove) -> Result<super::ChangeSet, TapRefusal> {
        let st = self.tap.ok_or(TapRefusal::Off)?;
        let stations = self.tap_stations().ok_or(TapRefusal::NoStations)?;
        let at = self.cursor_index(&stations);
        let next = match dir {
            TapMove::Prev if st.at_end => Some(stations.len() - 1),
            TapMove::Prev => at.and_then(|i| i.checked_sub(1)),
            TapMove::Next => match at {
                Some(i) if i + 1 < stations.len() => Some(i + 1),
                Some(_) => {
                    self.set_at_end(true);
                    None
                }
                None => Some(0),
            },
            TapMove::PrevLine | TapMove::NextLine => {
                let cur = at.unwrap_or(0);
                let line = stations[cur].line;
                let pos = self.station_in_line(&stations, cur);
                let lines = distinct_lines(&stations);
                let k = lines.iter().position(|x| *x == line).unwrap_or(0);
                let target = if dir == TapMove::PrevLine {
                    k.checked_sub(1)
                } else {
                    (k + 1 < lines.len()).then_some(k + 1)
                };
                target.map(|k| {
                    let of: Vec<usize> = (0..stations.len())
                        .filter(|&i| stations[i].line == lines[k])
                        .collect();
                    of[pos.min(of.len() - 1)]
                })
            }
        };
        if let Some(i) = next {
            self.set_at_end(false);
            self.selection = stations[i].sel;
        }
        Ok(self.change_set(Vec::new(), false))
    }

    /// 跳轉之後（tap-flow §2.1）：找出時間早於 `eff` 的最後一站，移到它的下一站（剛好在 `eff` 上的那一站也算在內）；
    /// 沒有這樣的站就移到第一站。
    pub fn tap_after(&mut self, eff: i64) -> Result<super::ChangeSet, TapRefusal> {
        self.tap.ok_or(TapRefusal::Off)?;
        let stations = self.tap_stations().ok_or(TapRefusal::NoStations)?;
        let last_before = stations
            .iter()
            .rposition(|s| self.station_time(s.sel).is_some_and(|t| t < eff));
        match last_before.map(|i| i + 1) {
            Some(i) if i >= stations.len() => {
                self.selection = stations[stations.len() - 1].sel;
                self.set_at_end(true);
            }
            Some(i) => {
                self.selection = stations[i].sel;
                self.set_at_end(false);
            }
            None => {
                self.selection = stations[0].sel;
                self.set_at_end(false);
            }
        }
        Ok(self.change_set(Vec::new(), false))
    }

    /// 蓋章（tap-flow §2.2、§2.3）：`eff` 是有效時間；`advance`＝播放中或寬限時間內（待命時不前進）。
    pub fn tap_stamp(
        &mut self,
        eff: i64,
        advance: bool,
    ) -> Result<(super::ChangeSet, Stamped), TapRefusal> {
        let st = self.tap.ok_or(TapRefusal::Off)?;
        if st.at_end {
            return Err(TapRefusal::AtEnd);
        }
        let stations = self.tap_stations().ok_or(TapRefusal::NoStations)?;
        let mut here = self.selection;
        let info = self.station_info(here);
        let station = here.station;
        let prev_time = self.cursor_index(&stations).and_then(|i| {
            stations[..i]
                .iter()
                .rev()
                .find_map(|s| self.station_time(s.sel))
        });
        let (mut cs, unchanged) =
            match self.apply_time_as(TimeAction::Stamp { station, eff }, "stamp") {
                Ok(cs) => (cs, false),
                Err(Refusal::Unchanged) => (self.change_set(Vec::new(), false), true),
                Err(e) => return Err(TapRefusal::Time(e)),
            };
        let mut filled = 0;
        if !unchanged && let Some((_, line)) = here.line {
            self.tap_touched.insert(line);
            if let Some(o) = self.tap_fill {
                let shift;
                (filled, shift) = self.tap_autofill(here, &o);
                // 補時間時切開了游標前面的單位：游標那一站（剛蓋的單位）跟著往後挪，下一站才是真正的下一個字
                if let Station::Unit(i) = here.station
                    && shift > 0
                {
                    here.station = Station::Unit(i + shift);
                    self.selection = here;
                }
                if filled > 0 {
                    cs = self.change_set(cs.lines, cs.reordered);
                }
            }
        }
        let order = match prev_time {
            Some(p) if eff < p => Order::Reverse,
            Some(p) if eff == p => Order::ZeroGap,
            _ => Order::Ok,
        };
        let mut reached_end = false;
        if advance {
            // 換組（非主軌）之後站序可能變了：照新的站序找下一站
            let stations = self.tap_stations().unwrap_or_default();
            let i = stations.iter().position(|s| s.sel == here);
            match i {
                Some(i) if i + 1 < stations.len() => self.selection = stations[i + 1].sel,
                _ => {
                    self.set_at_end(true);
                    reached_end = true;
                }
            }
            if !unchanged {
                // 重做時游標回到「那一步做完」的位置：它的下一站（tap-flow §2.3）
                self.history.set_last_after(self.selection);
            }
            cs = self.change_set(cs.lines, cs.reordered);
        }
        Ok((
            cs,
            Stamped {
                at: here,
                value: eff,
                overwrote: info.is_some_and(|i| i.existing.is_some()),
                coupled: info.is_some_and(|i| i.coupled.is_some()),
                order,
                advanced: advance,
                reached_end,
                unchanged,
                filled,
                reading_out: self.reading_out(here),
            },
        ))
    }

    /// 這一站（照全假名打點的一段讀音）的讀音有沒有超出親文字的範圍。
    fn reading_out(&self, at: Selection) -> bool {
        let (Station::Kana(k), Some((t, l))) = (at.station, at.line) else {
            return false;
        };
        let word = self.locate(t, l).and_then(|(ti, li)| {
            let line = &self.doc.tracks[ti].lines[li];
            let w = match kana_stops(line).get(k)? {
                ReadingStop::Segment { w, .. } | ReadingStop::Piece { w, .. } => *w,
                _ => return None,
            };
            line.words.get(w).map(|w| w.id)
        });
        word.is_some_and(|w| crate::timecheck::reading_out_of_range(&self.doc, t, l, w).is_some())
    }

    /// 游標那一站的預告（有沒有時間、會不會連動）；不在打點模式或在終點時 None。
    pub fn tap_info(&self) -> Option<StationInfo> {
        let st = self.tap?;
        if st.at_end {
            return None;
        }
        self.station_info(self.selection)
    }

    /// 游標之後的那一站（歌詞表上淡色預告；tap-flow §2.1）；不在打點模式、在終點或已是最後一站時 None。
    #[must_use]
    pub fn tap_next(&self) -> Option<Selection> {
        if self.tap?.at_end {
            return None;
        }
        let stations = self.tap_stations()?;
        let i = self.cursor_index(&stations)?;
        stations.get(i + 1).map(|s| s.sel)
    }

    /// 游標在這一行的第幾站（從 0 起）與這一行共幾站，照目前的打點對象（打之前看得到這一行要按幾下）。
    /// 不在打點模式、在終點或游標不在站上時 None。
    pub fn tap_line_position(&self) -> Option<(usize, usize)> {
        let st = self.tap?;
        if st.at_end {
            return None;
        }
        let stations = self.tap_stations()?;
        let i = self.cursor_index(&stations)?;
        let line = stations[i].line;
        let n = stations.iter().filter(|s| s.line == line).count();
        Some((self.station_in_line(&stations, i), n))
    }

    /// 預捲的基準（tap-flow §2.5 第 2～4 條；第 1、5 條「播放頭」由畫面決定）：游標那一站的時間；游標在同時歌詞行、
    /// 這一行的開始推不出來時借配對的主歌詞行；那一站沒有時間時，游標前面最近一個有時間的站。在終點時以最後一站為準。
    pub fn tap_preroll_base(&self) -> Option<i64> {
        self.tap?;
        let stations = self.tap_stations()?;
        let i = self.cursor_index(&stations)?;
        if let Some(t) = self.station_time(stations[i].sel) {
            return Some(t);
        }
        if let Some((t, l)) = stations[i].sel.line
            && let Some((ti, li)) = self.locate(t, l)
            && self.doc.tracks[ti].role == TrackRole::Simultaneous
        {
            let times = crate::time::TrackTimes::new(
                &self.doc,
                &self.doc.tracks[ti],
                crate::time::TimeContext::without_audio(&self.doc),
            );
            if let Some(s) = times.line_start(li) {
                return Some(s);
            }
        }
        stations[..i]
            .iter()
            .rev()
            .find_map(|s| self.station_time(s.sel))
    }

    /// 「循環目前行」要循環的那一行（tap-flow §2.4；打點模式內外都一樣）：選取所在的行；在翻譯、羅馬字列時是它所屬的
    /// 主歌詞行。回傳（軌 id, 行 id, 有效開始, 有效結束或 None＝到曲尾）。
    ///
    /// - 主歌詞行：開始＝行頭（沒有時第一個有開始的單位）；結束＝明寫的行尾，沒有時下一行的開始，也沒有就到曲尾。
    /// - 同時歌詞行：照 ir-reference §5.2 的非主軌行推算（開始推不出來時借配對的主歌詞行；結束照 §12.1 第 1 項）。
    pub fn line_loop_span(
        &self,
        duration_ms: Option<i64>,
    ) -> Result<(Id, Id, i64, Option<i64>), LoopRefusal> {
        let (t, l) = self.selection.line.ok_or(LoopRefusal::NoSelection)?;
        let (mut ti, mut li) = self.locate(t, l).ok_or(LoopRefusal::NoSelection)?;
        if !is_tap_track(self.doc.tracks[ti].role) {
            let main_ti = self
                .doc
                .tracks
                .iter()
                .position(|x| x.role == TrackRole::Main)
                .ok_or(LoopRefusal::BeforeFirstLine)?;
            let owners =
                crate::edit::groups::owners(Some(&self.doc.tracks[main_ti]), &self.doc.tracks[ti]);
            match owners.get(li) {
                Some(crate::edit::groups::Owner::Main(m)) => {
                    ti = main_ti;
                    li = *m;
                }
                _ => return Err(LoopRefusal::BeforeFirstLine),
            }
        }
        let track = &self.doc.tracks[ti];
        let ctx = match duration_ms {
            Some(d) => crate::time::TimeContext::with_audio(d),
            None => crate::time::TimeContext::without_audio(&self.doc),
        };
        let times = crate::time::TrackTimes::new(&self.doc, track, ctx);
        let line = &track.lines[li];
        let off = crate::time::offset_of(&self.doc);
        let (start, end) = if track.role == TrackRole::Main {
            let start = line
                .start
                .or_else(|| line.words.iter().find_map(|w| w.start))
                .map(|m| i64::from(m.get()) + off)
                .ok_or(LoopRefusal::NoStart)?;
            let mut end = line.end.map(|m| i64::from(m.get()) + off).or_else(|| {
                (li + 1..track.lines.len())
                    .filter(|&k| track.lines[k].kind == LineKind::Lyric)
                    .find_map(|k| times.line_start(k).filter(|s| *s > start))
            });
            // 照全假名打點：獨立的行取行尾與假名行的行尾較晚的那一個（tap-flow §2.7）
            if self.tap.is_some_and(|s| s.target == TapTarget::Kana)
                && line.reading_timing == crate::ir::ReadingTiming::Independent
                && let Some(re) = line.reading_end.map(|m| i64::from(m.get()) + off)
                && end.is_some_and(|e| re > e)
            {
                end = Some(re);
            }
            (start, end)
        } else {
            let start = times.line_start(li).ok_or(LoopRefusal::NoStart)?;
            (start, times.line_end(li).filter(|e| *e > start))
        };
        Ok((track.id, line.id, start, end))
    }

    /// 「播放選取範圍」「循環選取範圍」的時間（有效時間；studio-ui §2.2）：有範圍時從第一站的開始到最後一站的結束
    /// （一行的範圍蓋到單位時用單位，整行時用行）；沒有範圍時選在單位上是那個單位、選在行頭是那一行。
    /// 結束是推算的（沒有明寫時照 ir-reference §5.2）；推不出來時 None＝到曲尾。
    pub fn selection_span(
        &self,
        duration_ms: Option<i64>,
    ) -> Result<(i64, Option<i64>), LoopRefusal> {
        let (t, l) = self.selection.line.ok_or(LoopRefusal::NoSelection)?;
        let (ti, li) = self.locate(t, l).ok_or(LoopRefusal::NoSelection)?;
        let ctx = match duration_ms {
            Some(d) => crate::time::TimeContext::with_audio(d),
            None => crate::time::TimeContext::without_audio(&self.doc),
        };
        let track = &self.doc.tracks[ti];
        let times = crate::time::TrackTimes::new(&self.doc, track, ctx);
        let index = |id: Id| track.lines.iter().position(|x| x.id == id);
        let (first, last) = match self.range_lines() {
            Some((_, spans)) if !spans.is_empty() => {
                let a = spans[0];
                let b = spans[spans.len() - 1];
                (
                    (
                        index(a.0).ok_or(LoopRefusal::NoSelection)?,
                        a.1.map(|x| x.0),
                    ),
                    (
                        index(b.0).ok_or(LoopRefusal::NoSelection)?,
                        b.1.map(|x| x.1),
                    ),
                )
            }
            _ => {
                let unit = match self.selection.station {
                    Station::Unit(i) if i < track.lines[li].words.len() => Some(i),
                    _ => None,
                };
                ((li, unit), (li, unit))
            }
        };
        let start = match first.1 {
            Some(u) => times.word_start(first.0, u),
            None => times.line_start(first.0),
        }
        .ok_or(LoopRefusal::NoStart)?;
        let end = match last.1 {
            Some(u) => times.word_end(last.0, u),
            None => times.line_end(last.0),
        }
        .filter(|e| *e > start);
        Ok((start, end))
    }

    // ------------------------------------------------------------------ 內部

    fn set_at_end(&mut self, v: bool) {
        if let Some(s) = self.tap.as_mut() {
            s.at_end = v;
        }
    }

    /// 進入打點模式時的起點：選取（翻譯、羅馬字列換成所屬的主歌詞行），沒有時主歌詞軌第一行。
    fn tap_start_selection(&self) -> Option<Selection> {
        if let Some((t, l)) = self.selection.line
            && let Some((ti, li)) = self.locate(t, l)
        {
            let track = &self.doc.tracks[ti];
            if is_tap_track(track.role) {
                return Some(self.selection);
            }
            let main = self.doc.main_track()?;
            let paired = track.lines[li]
                .pair
                .filter(|p| main.lines.iter().any(|m| m.id == *p));
            let line = paired.or_else(|| main.lines.iter().find(|m| tappable(m)).map(|m| m.id))?;
            return Some(Selection::at(main.id, line, Station::Head));
        }
        let main = self.doc.main_track()?;
        let line = main.lines.iter().find(|m| tappable(m))?;
        Some(Selection::at(main.id, line.id, Station::Head))
    }

    /// 選取換成這個打點對象的站：行頭 → 行頭；逐字 → 單位（行頭換成第一個單位；沒有行尾一站時行尾換成最後一個單位）。
    fn normalize(&self, sel: Selection, target: TapTarget) -> Selection {
        let Some((t, l)) = sel.line else { return sel };
        let Some((ti, li)) = self.locate(t, l) else {
            return sel;
        };
        let line = &self.doc.tracks[ti].lines[li];
        let n = line.words.len();
        let end_stop = self.tap.is_none_or(|s| s.end_stop);
        let stops = reading_stops(line);
        // 假名行的站在第幾個單位（換回逐字時用）
        let word_of = |k: usize| stops.get(k).and_then(|s| s.word()).unwrap_or(0);
        let kstops = kana_stops(line);
        let kana_word = |k: usize| kstops.get(k).and_then(|s| s.word()).unwrap_or(0);
        let station = match (target, sel.station) {
            (TapTarget::Line, _) => Station::Head,
            (TapTarget::Word, _) if n == 0 => Station::Head,
            (TapTarget::Word, Station::Head) => Station::Unit(0),
            (TapTarget::Word, Station::Unit(i)) => Station::Unit(i.min(n - 1)),
            (TapTarget::Word, Station::Reading(k)) => Station::Unit(word_of(k).min(n - 1)),
            (TapTarget::Word, Station::Kana(k)) => Station::Unit(kana_word(k).min(n - 1)),
            (TapTarget::Word, Station::End | Station::ReadingEnd | Station::KanaEnd)
                if end_stop =>
            {
                Station::End
            }
            (TapTarget::Word, Station::End | Station::ReadingEnd | Station::KanaEnd) => {
                Station::Unit(n - 1)
            }
            // 假名行時間不獨立的行沒有讀音行的站：不換（呼叫端照站序處理）
            (TapTarget::Reading, s) if stops.is_empty() => s,
            (TapTarget::Reading, Station::Head) => Station::Reading(0),
            (TapTarget::Reading, Station::Unit(i)) => Station::Reading(
                stops
                    .iter()
                    .position(|s| s.word().is_some_and(|w| w >= i))
                    .unwrap_or(0),
            ),
            (TapTarget::Reading, Station::Reading(k) | Station::Kana(k)) => {
                Station::Reading(k.min(stops.len() - 1))
            }
            (TapTarget::Reading, Station::End | Station::ReadingEnd | Station::KanaEnd) => {
                Station::ReadingEnd
            }
            // 照全假名打點（tap-flow §2.7 換打點對象時游標的對應）
            (TapTarget::Kana, _) if kstops.is_empty() => Station::KanaEnd,
            (TapTarget::Kana, Station::Head) => Station::Kana(0),
            (TapTarget::Kana, Station::Unit(i)) => Station::Kana(
                (0..kstops.len())
                    .find(|&k| kana_unit_of(line, k) == Some(i))
                    .or_else(|| kstops.iter().position(|s| s.word().is_some_and(|w| w >= i)))
                    .unwrap_or(0),
            ),
            (TapTarget::Kana, Station::Reading(k) | Station::Kana(k)) => {
                Station::Kana(k.min(kstops.len() - 1))
            }
            (TapTarget::Kana, Station::End | Station::ReadingEnd | Station::KanaEnd)
                if end_stop =>
            {
                Station::KanaEnd
            }
            (TapTarget::Kana, Station::End | Station::ReadingEnd | Station::KanaEnd) => {
                Station::Kana(kstops.len() - 1)
            }
        };
        Selection::at(t, l, station)
    }

    /// 這一站所在的行有讀音行的站（假名行時間獨立）。
    fn has_reading_stops(&self, sel: Selection) -> bool {
        self.line_of(sel)
            .is_some_and(|l| tappable(l) && !reading_stops(l).is_empty())
    }

    /// 游標所在的那條軌的站序；不在打點模式或沒有站時 None。
    fn tap_stations(&self) -> Option<Vec<Stop>> {
        self.tap_stations_at(self.selection)
    }

    /// `sel` 所在的那條軌的站序。
    fn tap_stations_at(&self, sel: Selection) -> Option<Vec<Stop>> {
        self.sync_stakes();
        let st = self.tap?;
        let (t, _) = sel.line?;
        let ti = self.doc.tracks.iter().position(|x| x.id == t)?;
        let track = &self.doc.tracks[ti];
        let mut out = Vec::new();
        for l in track.lines.iter().filter(|l| tappable(l)) {
            let at = |s| Stop {
                line: l.id,
                sel: Selection::at(track.id, l.id, s),
            };
            match st.target {
                TapTarget::Line => out.push(at(Station::Head)),
                TapTarget::Word if l.words.is_empty() => out.push(at(Station::Head)),
                TapTarget::Word => {
                    out.extend((0..l.words.len()).map(|i| at(Station::Unit(i))));
                    if st.end_stop {
                        out.push(at(Station::End));
                    }
                }
                TapTarget::Reading => {
                    let n = reading_stops(l).len();
                    if n > 0 {
                        out.extend((0..n).map(|k| at(Station::Reading(k))));
                        out.push(at(Station::ReadingEnd));
                    }
                }
                TapTarget::Kana => {
                    out.extend((0..kana_stops(l).len()).map(|k| at(Station::Kana(k))));
                    if st.end_stop {
                        out.push(at(Station::KanaEnd));
                    }
                }
            }
        }
        (!out.is_empty()).then_some(out)
    }

    fn cursor_index(&self, stations: &[Stop]) -> Option<usize> {
        stations.iter().position(|s| s.sel == self.selection)
    }

    /// 這一站在它那一行裡是第幾站（↑／↓ 換行時保持位置）。
    fn station_in_line(&self, stations: &[Stop], i: usize) -> usize {
        let line = stations[i].line;
        stations[..i].iter().filter(|s| s.line == line).count()
    }

    fn line_of(&self, sel: Selection) -> Option<&Line> {
        let (t, l) = sel.line?;
        let (ti, li) = self.locate(t, l)?;
        Some(&self.doc.tracks[ti].lines[li])
    }

    /// 選到的那一站設成 `eff`（有效時間）會怎樣：行頭或第一個單位會不會一起改、有沒有比前一個時間早或同值。沒有選取時 None。
    #[must_use]
    pub fn set_time_note(&self, eff: i64) -> Option<SetTimeNote> {
        self.set_time_note_at(self.selection, eff)
    }

    /// 同 [`Self::set_time_note`]，指定哪一站：「設定時間…」開著時打點游標可能自己移走，提示照打開時選的那一站算。
    #[must_use]
    pub fn set_time_note_at(&self, sel: Selection, eff: i64) -> Option<SetTimeNote> {
        let (t, l) = sel.line?;
        let (ti, li) = self.locate(t, l)?;
        let off = crate::time::offset_of(&self.doc);
        let lines = &self.doc.tracks[ti].lines;
        let line = &lines[li];
        let first = line.words.first().map(|w| w.start);
        let coupled = match sel.station {
            Station::Head if first.is_some_and(|f| f.is_none() || f == line.start) => {
                Some(Station::Unit(0))
            }
            Station::Unit(0) if first.is_some_and(|f| line.start.is_none() || f == line.start) => {
                Some(Station::Head)
            }
            _ => None,
        };
        let last_of = |x: &Line, n: usize| x.words[..n].iter().rev().find_map(|w| w.start);
        let here = match sel.station {
            Station::Unit(i) if i > 0 => last_of(line, i.min(line.words.len())).or(line.start),
            Station::End => last_of(line, line.words.len()).or(line.start),
            _ => None,
        };
        let prev = match sel.station {
            Station::Head | Station::Unit(_) | Station::End => here.or_else(|| {
                lines[..li]
                    .iter()
                    .rev()
                    .filter(|x| x.kind == LineKind::Lyric)
                    .find_map(|x| last_of(x, x.words.len()).or(x.start))
            }),
            _ => None,
        };
        let order = match prev.map(|m| i64::from(m.get()) + off) {
            Some(p) if eff < p => Order::Reverse,
            Some(p) if eff == p => Order::ZeroGap,
            _ => Order::Ok,
        };
        Some(SetTimeNote { coupled, order })
    }

    /// 選到的那一站的有效時間（「播放 ▸ 播放頭移到選取處」用；沒選或那一站沒有時間時 None；Qt 版 editing.py 的 station_time）。
    #[must_use]
    pub fn selection_time(&self) -> Option<i64> {
        self.station_time(self.selection())
    }

    /// 一站自己的有效時間（單位的開始沒有時，第一個單位用行頭；ir-reference §5.2）。
    fn station_time(&self, sel: Selection) -> Option<i64> {
        let line = self.line_of(sel)?;
        let off = crate::time::offset_of(&self.doc);
        let eff = |m: crate::ir::Ms| i64::from(m.get()) + off;
        match sel.station {
            Station::Head => line.start.map(eff),
            Station::End => line.end.map(eff),
            Station::Unit(i) => {
                let w = line.words.get(i)?;
                w.start.or(if i == 0 { line.start } else { None }).map(eff)
            }
            Station::Kana(k) => match kana_unit_of(line, k) {
                // 單位的第一站用單位的有效開始（第一個單位沒有開始時是行頭）
                Some(w) => line.words[w]
                    .start
                    .or(if w == 0 { line.start } else { None })
                    .map(eff),
                None => crate::edit::actions::get(line, sel.station)
                    .flatten()
                    .map(eff),
            },
            Station::Reading(_) | Station::ReadingEnd | Station::KanaEnd => {
                crate::edit::actions::get(line, sel.station)
                    .flatten()
                    .map(eff)
            }
        }
    }

    fn station_info(&self, sel: Selection) -> Option<StationInfo> {
        let line = self.line_of(sel)?;
        let off = crate::time::offset_of(&self.doc);
        let eff = |m: crate::ir::Ms| i64::from(m.get()) + off;
        let own = crate::edit::actions::get(line, sel.station)?;
        let first = line.words.first().map(|w| w.start);
        let coupled = match (sel.station, first) {
            (Station::Head, Some(f)) if f == line.start || f.is_none() => Some(Station::Unit(0)),
            // 蓋第一個單位時行頭一律跟著改（暫定，PV-9）
            (Station::Unit(0), Some(_)) => Some(Station::Head),
            (Station::Kana(k), _) => kana_unit_of(line, k).map(Station::Unit),
            _ => None,
        };
        let with_head = matches!(sel.station, Station::Kana(0)) && kana_unit_of(line, 0).is_some();
        // 第一個單位沒有自己的時間時照行頭：蓋下去行頭會一起改，原本的時間也要寫出來
        let head = |w: usize| if w == 0 { line.start } else { None };
        let coupled_existing = match (sel.station, coupled) {
            (Station::Kana(_), Some(Station::Unit(w))) => {
                line.words.get(w).and_then(|x| x.start.or(head(w)).map(eff))
            }
            _ => None,
        };
        let no_reading = match sel.station {
            Station::Kana(k) => kana_stops(line).get(k).is_some_and(|s| {
                matches!(s, ReadingStop::Bare { .. })
                    && reading_stop_text(line, *s).chars().any(|c| {
                        matches!(
                            crate::chars::class_of(c),
                            Some(crate::chars::Class::Letter(crate::chars::Letter::Han))
                        )
                    })
            }),
            _ => false,
        };
        Some(StationInfo {
            at: sel,
            existing: match sel.station {
                Station::Unit(i) => own.or(head(i)),
                _ => own,
            }
            .map(eff),
            coupled,
            with_head,
            coupled_existing,
            no_reading,
        })
    }
}

/// 一站：所在的行與選取。
#[derive(Clone, Copy, Debug)]
struct Stop {
    line: Id,
    sel: Selection,
}

fn is_tap_track(role: TrackRole) -> bool {
    matches!(role, TrackRole::Main | TrackRole::Simultaneous)
}

fn tappable(l: &Line) -> bool {
    l.kind == LineKind::Lyric
}

fn distinct_lines(stations: &[Stop]) -> Vec<Id> {
    let mut out: Vec<Id> = Vec::new();
    for s in stations {
        if out.last() != Some(&s.line) {
            out.push(s.line);
        }
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::edit::open::{OpenRequest, open_lyrics};
    use crate::plugins::host::{Host, NoCalls};
    use crate::settings::Settings;

    /// 三行：第一行逐字都有時間、第二行只有行頭、第三行沒有時間（合成的假名）。
    const SAMPLE: &str =
        "[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>\n[00:03.00]う え\n[00:00.00]\nお\n";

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
        .unwrap();
        Session::from_opened(opened, text.as_bytes().to_vec())
    }

    /// 不辨識演唱者前綴（內建預設 是開；測「A：」留在歌詞裡的情況用）。
    fn session_no_prefix(text: &str) -> Session {
        let calls = NoCalls;
        let host = Host::new(std::iter::empty(), &calls);
        let layer =
            crate::settings::parse_global(b"[conventions]\nrecognize_prefix = false\n").layer;
        let opened = open_lyrics(
            &host,
            &Settings::resolve(&[&layer]),
            &OpenRequest {
                bytes: text.as_bytes().to_vec(),
                ext: "lrc".into(),
                ..OpenRequest::default()
            },
        )
        .unwrap();
        Session::from_opened(opened, text.as_bytes().to_vec())
    }

    fn main_lines(s: &Session) -> Vec<Id> {
        s.document()
            .main_track()
            .unwrap()
            .lines
            .iter()
            .map(|l| l.id)
            .collect()
    }

    fn here(s: &Session) -> (usize, Station) {
        let lines = main_lines(s);
        let (_, l) = s.selection().line.unwrap();
        (
            lines.iter().position(|x| *x == l).unwrap(),
            s.selection().station,
        )
    }

    #[test]
    fn line_target_stamps_heads_and_advances_only_when_live() {
        let mut s = session(SAMPLE);
        s.tap_enter(TapTarget::Line, true).unwrap();
        assert_eq!(here(&s), (0, Station::Head));
        // 待命：蓋播放頭的位置、不前進
        let (_, st) = s.tap_stamp(900, false).unwrap();
        assert!(st.overwrote && st.coupled && !st.advanced);
        assert_eq!(here(&s), (0, Station::Head));
        // 打點中：前進
        s.tap_stamp(950, true).unwrap();
        assert_eq!(here(&s), (1, Station::Head));
        let lines = main_lines(&s);
        let l0 = &s.document().main_track().unwrap().lines[0];
        // 行頭與第一個單位同值：一起動（tap-flow §2.3）
        assert_eq!(
            (l0.start.unwrap().get(), l0.words[0].start.unwrap().get()),
            (950, 950)
        );
        assert_eq!(lines.len(), 4);
    }

    #[test]
    fn set_time_tells_what_moves_along_and_what_goes_backwards() {
        let mut s = session(SAMPLE);
        let lines = main_lines(&s);
        let track = s.document().main_track().unwrap().id;
        // 第一行的行頭和第一個單位同值：一起改
        s.select(Selection::at(track, lines[0], Station::Head));
        let n = s.set_time_note(900).unwrap();
        assert_eq!((n.coupled, n.order), (Some(Station::Unit(0)), Order::Ok));
        // 第二個單位：比前一個（00:01.000）早、同值、晚
        s.select(Selection::at(track, lines[0], Station::Unit(1)));
        assert_eq!(s.set_time_note(999).unwrap().order, Order::Reverse);
        assert_eq!(s.set_time_note(1000).unwrap().order, Order::ZeroGap);
        let n = s.set_time_note(1001).unwrap();
        assert_eq!((n.coupled, n.order), (None, Order::Ok));
        // 指定哪一站時，和目前選的是哪一站無關
        let second = Selection::at(track, lines[0], Station::Unit(1));
        s.select(Selection::at(track, lines[1], Station::Head));
        assert_eq!(
            s.set_time_note_at(second, 999).unwrap().order,
            Order::Reverse
        );
        assert_eq!(s.set_time_note_at(second, 1001).unwrap().order, Order::Ok);
        // 下一行的行頭：和上一行最後一個單位比；第一個單位還沒有時間，跟著一起設
        let n = s.set_time_note(1200).unwrap();
        assert_eq!(
            (n.coupled, n.order),
            (Some(Station::Unit(0)), Order::Reverse)
        );
    }

    #[test]
    fn next_station_and_what_a_stamp_will_overwrite() {
        // 第一個字有讀音、第二個字是沒有讀音的漢字；都有時間
        let mut s = session("[00:01.00]<00:01.00>花<00:01.50>葉\n[00:03.00]う\n@Ruby1=花,はな\n");
        assert!(s.tap_next().is_none(), "不在打點模式");
        s.tap_enter(TapTarget::Kana, true).unwrap();
        let line = main_lines(&s)[0];
        let i = s.tap_info().unwrap();
        assert_eq!(i.coupled, Some(Station::Unit(0)));
        assert_eq!(i.coupled_existing, Some(1000));
        assert!(!i.no_reading && i.with_head);
        // 走到沒有讀音的漢字：下一站就是它
        let mut guard = 0;
        while !s.tap_info().unwrap().no_reading {
            let next = s.tap_next().unwrap();
            s.tap_move(TapMove::Next).unwrap();
            assert_eq!(s.selection(), next, "預告的就是真正走到的那一站");
            guard += 1;
            assert!(guard < 10, "走不到沒有讀音的漢字");
        }
        let i = s.tap_info().unwrap();
        assert_eq!(i.coupled, Some(Station::Unit(1)));
        assert_eq!(i.coupled_existing, Some(1500));
        assert_eq!(s.selection().line.unwrap().1, line);
        // 最後一站沒有下一站
        while s.tap_next().is_some() {
            s.tap_move(TapMove::Next).unwrap();
        }
        assert!(s.tap_info().is_some());
    }

    #[test]
    fn line_position_counts_the_stations_of_the_target() {
        // 逐字時「あ」「い」＋行尾＝3 站；照全假名打點時沒有讀音的「ありがとう」一個假名一站
        let mut s = session("[00:01.00]<00:01.00>あ<00:01.50>い\n[00:03.00]<00:03.00>ありがとう\n");
        assert_eq!(s.tap_line_position(), None);
        s.tap_enter(TapTarget::Word, true).unwrap();
        assert_eq!(s.tap_line_position(), Some((0, 3)));
        s.tap_move(TapMove::Next).unwrap();
        assert_eq!(s.tap_line_position(), Some((1, 3)));
        s.tap_exit();
        s.tap_enter(TapTarget::Kana, false).unwrap();
        s.tap_move(TapMove::NextLine).unwrap();
        // ↓ 保持在行裡的位置（第 2 站）
        assert_eq!(s.tap_line_position(), Some((1, 5)));
    }

    #[test]
    fn jumping_away_after_the_end_taps_where_you_jumped() {
        let mut s = session("[00:01.00]<00:01.00>あ<00:01.50>い\n");
        s.tap_enter(TapTarget::Word, true).unwrap();
        for v in [1000, 1400, 2000] {
            s.tap_stamp(v, true).unwrap();
        }
        // 選同一站不算跳走
        let end = s.selection();
        s.select(end);
        assert!(s.tap().unwrap().at_end);
        // 從驗證清單、移至跳到前面的字：不在終點了，下一次打點寫在那裡
        let (t, l) = end.line.unwrap();
        s.select(Selection::at(t, l, Station::Unit(1)));
        assert!(!s.tap().unwrap().at_end);
        s.tap_stamp(1450, true).unwrap();
        let l0 = &s.document().main_track().unwrap().lines[0];
        assert_eq!(l0.words[1].start.unwrap().get(), 1450);
    }

    #[test]
    fn word_target_has_a_line_end_stop_and_a_terminal() {
        let mut s = session("[00:01.00]<00:01.00>あ<00:01.50>い\n");
        s.tap_enter(TapTarget::Word, true).unwrap();
        assert_eq!(here(&s), (0, Station::Unit(0)));
        for v in [1000, 1400, 2000] {
            s.tap_stamp(v, true).unwrap();
        }
        // 最後一站是行尾；蓋完到終點
        let l0 = &s.document().main_track().unwrap().lines[0];
        assert_eq!(l0.end.unwrap().get(), 2000);
        assert!(s.tap().unwrap().at_end && s.tap_info().is_none());
        assert_eq!(s.tap_stamp(2100, true).unwrap_err(), TapRefusal::AtEnd);
        // ← 回到最後一站
        s.tap_move(TapMove::Prev).unwrap();
        assert!(!s.tap().unwrap().at_end);
        assert_eq!(here(&s), (0, Station::End));
        // 不停行尾時沒有那一站
        let mut s = session("[00:01.00]<00:01.00>あ<00:01.50>い\n");
        s.tap_enter(TapTarget::Word, false).unwrap();
        s.tap_stamp(1000, true).unwrap();
        let (_, st) = s.tap_stamp(1500, true).unwrap();
        assert!(st.reached_end);
    }

    #[test]
    fn order_is_reported_not_fixed() {
        let mut s = session("[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>う\n");
        s.tap_enter(TapTarget::Word, true).unwrap();
        s.tap_move(TapMove::Next).unwrap();
        // 比前一站早：照蓋、回報逆序
        let (_, st) = s.tap_stamp(800, true).unwrap();
        assert_eq!(st.order, Order::Reverse);
        let (_, st) = s.tap_stamp(800, true).unwrap();
        assert_eq!(st.order, Order::ZeroGap);
        let w = &s.document().main_track().unwrap().lines[0].words;
        assert_eq!(
            (w[1].start.unwrap().get(), w[2].start.unwrap().get()),
            (800, 800)
        );
    }

    #[test]
    fn negative_after_offset_is_refused_and_the_cursor_stays() {
        let mut s = session("[offset:+500]\n[00:01.00]あ\n[00:02.00]い\n");
        s.tap_enter(TapTarget::Line, true).unwrap();
        // [offset:+500] 是提早 500 ms：有效時間＝標籤 − 500；有效 100 → 標籤 600，可以
        assert!(s.tap_stamp(100, true).is_ok());
        let before = s.selection();
        // 有效 −600 → 標籤 −100：擋下、不前進
        let e = s.tap_stamp(-600, true).unwrap_err();
        assert_eq!(e, TapRefusal::Time(Refusal::NegativeAfterOffset));
        assert_eq!(s.selection(), before);
    }

    #[test]
    fn undo_and_redo_put_the_cursor_back() {
        let mut s = session(SAMPLE);
        s.tap_enter(TapTarget::Line, true).unwrap();
        s.tap_stamp(1100, true).unwrap();
        assert_eq!(here(&s), (1, Station::Head));
        let cs = s.undo().unwrap();
        assert_eq!(cs.undo, None);
        // 復原：游標回到被復原的那一站
        assert_eq!(here(&s), (0, Station::Head));
        s.redo().unwrap();
        // 重做：游標回到那一步做完時的位置（下一站）
        assert_eq!(here(&s), (1, Station::Head));
        assert_eq!(s.history.undo_label().unwrap().kind, "stamp");
    }

    #[test]
    fn jumps_land_after_the_new_position() {
        let mut s = session(
            "[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>\n[00:03.00]<00:03.00>う<00:03.50>え<00:04.00>\n",
        );
        s.tap_enter(TapTarget::Word, true).unwrap();
        // 早於 1.6 秒的最後一站是「い」（1.5）→ 它的下一站：第一行的行尾
        s.tap_after(1600).unwrap();
        assert_eq!(here(&s), (0, Station::End));
        // 剛好在一站上：那一站也算在內
        s.tap_after(3000).unwrap();
        assert_eq!(here(&s), (1, Station::Unit(0)));
        // 比所有的站都早：第一站
        s.tap_after(0).unwrap();
        assert_eq!(here(&s), (0, Station::Unit(0)));
        // 比所有的站都晚：終點
        s.tap_after(9000).unwrap();
        assert!(s.tap().unwrap().at_end);
    }

    #[test]
    fn arrows_stay_on_the_track_and_targets_map_the_cursor() {
        let mut s = session(SAMPLE);
        s.tap_enter(TapTarget::Word, true).unwrap();
        s.tap_move(TapMove::Next).unwrap();
        assert_eq!(here(&s), (0, Station::Unit(1)));
        s.tap_move(TapMove::NextLine).unwrap();
        // 第二行只有一個單位（沒有逐字標籤的文字是一個單位）：第 2 站是行尾
        assert_eq!(here(&s).0, 1);
        s.tap_set_target(TapTarget::Line).unwrap();
        assert_eq!(here(&s), (1, Station::Head));
        s.tap_move(TapMove::PrevLine).unwrap();
        assert_eq!(here(&s), (0, Station::Head));
    }

    #[test]
    fn preroll_base_falls_back_to_the_previous_timed_station() {
        let mut s = session(SAMPLE);
        s.tap_enter(TapTarget::Line, true).unwrap();
        assert_eq!(s.tap_preroll_base(), Some(1000));
        // 第四行沒有時間：往前找有時間的站（第三行的行頭 0）
        s.tap_move(TapMove::NextLine).unwrap();
        s.tap_move(TapMove::NextLine).unwrap();
        s.tap_move(TapMove::NextLine).unwrap();
        assert_eq!(here(&s), (3, Station::Head));
        assert_eq!(s.tap_preroll_base(), Some(0));
    }

    #[test]
    fn loop_span_uses_line_end_then_next_line() {
        let mut s = session(
            "[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>
[00:03.00]う
え
",
        );
        let lines = main_lines(&s);
        let t = s.document().main_track().unwrap().id;
        s.select(Selection::at(t, lines[0], Station::Head));
        // 明寫的行尾
        assert_eq!(
            s.line_loop_span(Some(10_000)).unwrap().2
                ..s.line_loop_span(Some(10_000)).unwrap().3.unwrap(),
            1000..2000
        );
        // 沒有行尾：下一行的開始；也沒有：到曲尾（None）
        s.select(Selection::at(t, lines[1], Station::Head));
        assert_eq!(s.line_loop_span(Some(10_000)).unwrap().3, None);
        s.select(Selection::at(t, lines[2], Station::Head));
        assert_eq!(
            s.line_loop_span(Some(10_000)).unwrap_err(),
            LoopRefusal::NoStart
        );
        let mut s = session(
            "[00:01.00]あ
[00:04.00]い
",
        );
        let lines = main_lines(&s);
        let t = s.document().main_track().unwrap().id;
        s.select(Selection::at(t, lines[0], Station::Head));
        assert_eq!(s.line_loop_span(None).unwrap().3, Some(4000));
    }

    #[test]
    fn stamping_after_an_untimed_prefix_unit_pulls_a_later_head() {
        // PV-144：「A：」是沒有辨識成前綴的單位、沒有自己的時間；行頭是草稿的假時間（比這一下晚）。
        // 從「あ」開始蓋：行頭跟著改。行頭比這一下早時不動
        use crate::ir::Ms;
        const PRE: &str = "[02:23.10]A：<02:23.25>あ<02:23.50>い<02:24.00>
";
        let line = |s: &Session| s.document().main_track().unwrap().lines[0].clone();
        let mut s = session_no_prefix(PRE);
        assert_eq!(line(&s).words[0].text, "A：");
        let (t, l) = (s.document().main_track().unwrap().id, line(&s).id);
        s.tap_enter(TapTarget::Word, true).unwrap();
        s.tap_click(Selection::at(t, l, Station::Unit(1))).unwrap();
        s.tap_stamp(68_498, true).unwrap();
        let got = line(&s);
        assert_eq!(
            (got.start, got.words[1].start),
            (Ms::new(68_498), Ms::new(68_498))
        );
        // 行頭比這一下早：不動
        let mut s = session_no_prefix(
            "[00:10.00]A：<00:10.20>あ<00:11.00>い<00:12.00>
",
        );
        let (t, l) = (s.document().main_track().unwrap().id, line(&s).id);
        s.tap_enter(TapTarget::Word, true).unwrap();
        s.tap_click(Selection::at(t, l, Station::Unit(1))).unwrap();
        s.tap_stamp(10_500, true).unwrap();
        let got = line(&s);
        assert_eq!(
            (got.start, got.words[1].start),
            (Ms::new(10_000), Ms::new(10_500))
        );
    }

    #[test]
    fn word_stamp_on_the_first_unit_moves_a_different_head() {
        use crate::ir::Ms;
        // 行頭 1.0 秒、第一個單位 1.2 秒（不同的時間）：逐字蓋第一個單位時行頭一起改（暫定，PV-9）
        const DIFF: &str = "[00:01.00]<00:01.20>あ<00:01.50>い<00:02.00>
";
        let line = |s: &Session| s.document().main_track().unwrap().lines[0].clone();
        let mut s = session(DIFF);
        s.tap_enter(TapTarget::Word, true).unwrap();
        assert_eq!(here(&s), (0, Station::Unit(0)));
        assert_eq!(s.tap_info().unwrap().coupled, Some(Station::Head));
        let (_, st) = s.tap_stamp(1100, false).unwrap();
        assert!(st.coupled && !st.unchanged);
        let l = line(&s);
        assert_eq!((l.start, l.words[0].start), (Ms::new(1100), Ms::new(1100)));
        // 一步復原回到兩個不同的時間
        s.undo().unwrap();
        let l = line(&s);
        assert_eq!((l.start, l.words[0].start), (Ms::new(1000), Ms::new(1200)));
        // 第一個單位已經是這個值、行頭不同：仍然要改（不是「沒改」）
        let (_, st) = s.tap_stamp(1200, false).unwrap();
        assert!(!st.unchanged);
        assert_eq!(line(&s).start, Ms::new(1200));
        // 行頭那一站（打點對象 1）照原本的連動規則：第一個單位不同時不動它
        let mut s = session(DIFF);
        s.tap_enter(TapTarget::Line, true).unwrap();
        assert_eq!(here(&s), (0, Station::Head));
        s.tap_stamp(900, false).unwrap();
        let l = line(&s);
        assert_eq!((l.start, l.words[0].start), (Ms::new(900), Ms::new(1200)));
        // 時間標籤的「設定時間」也照原本的規則（只改第一個單位）
        let t = s.document().main_track().unwrap().id;
        let l0 = main_lines(&s)[0];
        s.tap_exit();
        s.select(Selection::at(t, l0, Station::Unit(0)));
        s.apply_time(TimeAction::Set {
            station: Station::Unit(0),
            eff: 1250,
        })
        .unwrap();
        assert_eq!(line(&s).start, Ms::new(900));
    }

    #[test]
    fn info_announces_overwrite_and_coupling() {
        let mut s = session(SAMPLE);
        s.tap_enter(TapTarget::Line, true).unwrap();
        let i = s.tap_info().unwrap();
        assert_eq!(
            (i.existing, i.coupled),
            (Some(1000), Some(Station::Unit(0)))
        );
        s.tap_move(TapMove::NextLine).unwrap();
        s.tap_move(TapMove::NextLine).unwrap();
        s.tap_move(TapMove::NextLine).unwrap();
        let i = s.tap_info().unwrap();
        assert_eq!(i.existing, None);
    }

    /// 主軌兩行（1.0 秒 a b、3.0 秒 c）、同時歌詞軌兩行（第一行配到主軌第二行、沒有時間；第二行沒配對、沒有時間）、
    /// 翻譯軌一行（配到主軌第一行）。合成的文字。
    fn multi_track() -> (Session, [Id; 5]) {
        use crate::ir::{Ms, Track, Word};
        let id = |n| Id::new(n).unwrap();
        let mut s = Session::new_empty();
        let word = |n, t: &str, ms: Option<u32>| {
            let mut w = Word::new(id(n), t);
            w.start = ms.and_then(Ms::new);
            w
        };
        let mut main = Track::new(id(1), TrackRole::Main);
        let mut m1 = Line::new(id(10));
        m1.start = Ms::new(1000);
        m1.words = vec![word(11, "a", Some(1000)), word(12, "b", Some(1500))];
        let mut m2 = Line::new(id(20));
        m2.start = Ms::new(3000);
        m2.words = vec![word(21, "c", Some(3000))];
        main.lines = vec![m1, m2];
        let mut sim = Track::new(id(2), TrackRole::Simultaneous);
        let mut s1 = Line::new(id(30));
        s1.pair = Some(id(20));
        s1.words = vec![word(31, "x", None), word(32, "y", None)];
        let mut s2 = Line::new(id(40));
        s2.words = vec![word(41, "z", None)];
        sim.lines = vec![s1, s2];
        let mut tr = Track::new(id(3), TrackRole::Translation);
        let mut t1 = Line::new(id(50));
        t1.pair = Some(id(10));
        t1.words = vec![word(51, "t", None)];
        tr.lines = vec![t1];
        s.doc.tracks = vec![main, sim, tr];
        s.doc.next_id = id(100);
        s.rebuild_rows();
        (s, [id(1), id(2), id(3), id(30), id(40)])
    }

    #[test]
    fn the_cursor_stays_on_its_track_and_simultaneous_lines_borrow_the_main_line() {
        let (mut s, [main, sim, tr, s1, s2]) = multi_track();
        // 選的是翻譯列：從它所屬的主歌詞行開始
        s.select(Selection::at(tr, Id::new(50).unwrap(), Station::Head));
        s.tap_enter(TapTarget::Word, true).unwrap();
        assert_eq!(
            s.selection(),
            Selection::at(main, Id::new(10).unwrap(), Station::Unit(0))
        );
        // 點翻譯列：游標不動
        let before = s.selection();
        assert_eq!(
            s.tap_click(Selection::at(tr, Id::new(50).unwrap(), Station::Head))
                .unwrap_err(),
            TapRefusal::NotStation
        );
        assert_eq!(s.selection(), before);
        // 點同時歌詞列：換到那條軌，之後只在那條軌上前進（x、y、行尾，下一行的 z）
        s.tap_click(Selection::at(sim, s1, Station::Unit(0)))
            .unwrap();
        let mut seen = vec![s.selection()];
        for _ in 0..3 {
            s.tap_move(TapMove::Next).unwrap();
            seen.push(s.selection());
        }
        assert!(seen.iter().all(|x| x.line.unwrap().0 == sim));
        assert_eq!(seen[3], Selection::at(sim, s2, Station::Unit(0)));
        // ↓ 不跳到別的軌：已經是這條軌的最後一行
        s.tap_move(TapMove::NextLine).unwrap();
        assert_eq!(s.selection().line.unwrap(), (sim, s2));
        // 同時歌詞行自己沒有時間：預捲的基準借配對的主歌詞行（3.0 秒）
        s.tap_click(Selection::at(sim, s1, Station::Unit(0)))
            .unwrap();
        assert_eq!(s.tap_preroll_base(), Some(3000));
        // 循環目前行：有效開始借配對的主行；沒配對也沒時間的行推不出開始 → 不能循環
        assert_eq!(s.line_loop_span(Some(10_000)).unwrap().2, 3000);
        s.tap_click(Selection::at(sim, s2, Station::Unit(0)))
            .unwrap();
        assert_eq!(
            s.line_loop_span(Some(10_000)).unwrap_err(),
            LoopRefusal::NoStart
        );
    }

    /// 雙行、第 2 行的假名行時間獨立（合成樣本：花→はな、が→が（只存時間）、咲→さ，く沒有讀音）。
    const DUAL: &[u8] =
        include_bytes!("../../../../../tests/fixtures/recognize/a2/002-dual-independent.lrc");

    /// 「這一行重來」照打點對象清：逐字清主行、讀音留著；讀音行只清讀音；照全假名打點兩邊都清。都是一步復原。
    #[test]
    fn restarting_a_line_clears_what_the_target_stamps() {
        let times = |l: &Line| -> (bool, bool) {
            let main =
                l.start.is_some() || l.end.is_some() || l.words.iter().any(|w| w.start.is_some());
            let reading = l.reading_end.is_some()
                || l.words
                    .iter()
                    .flat_map(|w| &w.readings)
                    .flat_map(|r| &r.segments)
                    .any(|x| x.start.is_some());
            (main, reading)
        };
        let targets = [
            (TapTarget::Line, (false, true)),
            (TapTarget::Word, (false, true)),
            (TapTarget::Reading, (true, false)),
            (TapTarget::Kana, (false, false)),
        ];
        // 沒分段的讀音一份一站（預設）與照切分規則，兩種都要站數不變
        let cases = targets.iter().flat_map(|t| [(*t, true), (*t, false)]);
        for ((target, left), whole) in cases {
            let mut s = session(std::str::from_utf8(DUAL).unwrap());
            let l = main_lines(&s)[1];
            let t = s.document().main_track().unwrap().id;
            let before = s.document().tracks.clone();
            assert_eq!(times(&before[0].lines[1]), (true, true));
            s.tap_set_whole_readings(whole);
            s.tap_enter(target, true).unwrap();
            let stops = |s: &Session| -> Vec<String> {
                let (list, _) = s.kana_stations(t, l).unwrap();
                list.into_iter().map(|x| x.1).collect()
            };
            let was = stops(&s);
            assert!(was.len() > 2, "{was:?}");
            s.tap_click(Selection::at(t, l, Station::Unit(1))).unwrap();
            let cursor = s.selection();
            assert!(s.tap_restart_line(t, l).unwrap().is_some(), "{target:?}");
            assert_eq!(
                stops(&s),
                was,
                "{target:?}（一份一站：{whole}）：讀音照原本的分段，站數不變"
            );
            let now = &s.document().main_track().unwrap().lines[1];
            assert_eq!(times(now), left, "{target:?}：（主行, 讀音）還有沒有時間");
            // 游標回得到第一站，馬上可以重打
            s.tap_click(Selection::at(t, l, Station::Unit(0))).unwrap();
            assert_eq!(s.tap_info().unwrap().existing, None, "{target:?}");
            s.undo().unwrap();
            assert_eq!(s.document().tracks, before, "{target:?}：一步復原");
            assert_eq!(s.selection(), cursor, "{target:?}：游標回到按之前的地方");
            assert_eq!(stops(&s), was);
            assert!(s.stakes_for_project().is_empty(), "樁也復原");
        }
        // 進打點之前選了好幾段（第 1、2 行）：只清要重來的那一行
        for target in [TapTarget::Line, TapTarget::Word, TapTarget::Kana] {
            let mut s = session(std::str::from_utf8(DUAL).unwrap());
            let l = main_lines(&s);
            let t = s.document().main_track().unwrap().id;
            let first = s.document().tracks[0].lines[0].clone();
            s.select(Selection::at(t, l[0], Station::Head));
            s.add_segment(Selection::at(t, l[1], Station::Head));
            assert_eq!(s.segment_count(), 2);
            s.tap_enter(target, true).unwrap();
            assert_eq!(s.segment_count(), 1, "{target:?}：打點只有一個游標");
            s.tap_restart_line(t, l[1]).unwrap();
            assert_eq!(
                s.document().tracks[0].lines[0],
                first,
                "{target:?}：別行不動"
            );
        }
        // 假名行時間共用主行的行：讀音行對象打不了，什麼都不清
        let mut s = session(std::str::from_utf8(DUAL).unwrap());
        let l = main_lines(&s)[0];
        let t = s.document().main_track().unwrap().id;
        let before = s.document().tracks.clone();
        s.tap_enter(TapTarget::Reading, true).unwrap();
        assert_eq!(
            s.tap_restart_line(t, l).unwrap_err(),
            TapRefusal::NotReadingLine
        );
        assert_eq!(s.document().tracks, before);
    }

    #[test]
    fn reading_line_stations_skip_shared_lines_and_never_touch_the_main_line() {
        let mut s = session(std::str::from_utf8(DUAL).unwrap());
        let lines = main_lines(&s);
        let t = s.document().main_track().unwrap().id;
        let main_before = s.document().main_track().unwrap().lines[1].clone();
        // 第 1 行的假名行時間共用主行：從第一個有讀音行的站開始
        s.tap_enter(TapTarget::Reading, true).unwrap();
        assert_eq!(here(&s), (1, Station::Reading(0)));
        assert_eq!(s.tap_info().unwrap().existing, Some(3100));
        let mut seen = vec![s.selection().station];
        while s.tap().is_some_and(|st| !st.at_end) {
            s.tap_move(TapMove::Next).unwrap();
            if !s.tap().unwrap().at_end {
                seen.push(s.selection().station);
            }
        }
        assert_eq!(
            seen,
            vec![
                Station::Reading(0),
                Station::Reading(1),
                Station::Reading(2),
                Station::Reading(3),
                Station::ReadingEnd
            ]
        );
        // く（沒有讀音）：蓋下去建只存時間的讀音，站數不變
        s.tap_click(Selection::at(t, lines[1], Station::Reading(3)))
            .unwrap();
        assert_eq!(s.tap_info().unwrap().existing, None);
        let (_, st) = s.tap_stamp(4200, true).unwrap();
        assert_eq!(st.order, Order::Ok);
        assert_eq!(s.selection().station, Station::ReadingEnd);
        let line = &s.document().main_track().unwrap().lines[1];
        let r = &line.words[2].readings[1];
        assert_eq!(
            (r.text.as_str(), r.base.map(|b| (b.from, b.to))),
            ("く", Some((1, 2)))
        );
        assert_eq!(r.segments[0].start, crate::ir::Ms::new(4200));
        // 主行一個時間都沒動
        let starts = |l: &Line| {
            (
                l.start,
                l.end,
                l.words.iter().map(|w| w.start).collect::<Vec<_>>(),
            )
        };
        assert_eq!(starts(line), starts(&main_before));
        assert!(crate::validate::check_structure(s.document()).is_empty());
        // 行尾一站：reading_end
        s.tap_stamp(4600, true).unwrap();
        assert_eq!(
            s.document().main_track().unwrap().lines[1].reading_end,
            crate::ir::Ms::new(4600)
        );
        // 復原兩步：回到讀進來的樣子
        s.undo().unwrap();
        s.undo().unwrap();
        assert_eq!(s.document().main_track().unwrap().lines[1], main_before);
        // 清除只存時間的讀音的時間：整份拿掉（回到沒有讀音的字）
        s.tap_click(Selection::at(t, lines[1], Station::Reading(1)))
            .unwrap();
        s.apply_time(TimeAction::Clear {
            station: Station::Reading(1),
        })
        .unwrap();
        let words = &s.document().main_track().unwrap().lines[1].words;
        assert!(words[1].readings.is_empty());
        // 站數不變：が 變回沒有讀音的一串字
        s.tap_click(Selection::at(t, lines[1], Station::Reading(1)))
            .unwrap();
        assert_eq!(s.tap_info().unwrap().existing, None);
        // 共用主行的行：按 3、點選都沒有作用
        s.tap_set_target(TapTarget::Word).unwrap();
        s.tap_click(Selection::at(t, lines[0], Station::Unit(1)))
            .unwrap();
        assert_eq!(
            s.tap_set_target(TapTarget::Reading).unwrap_err(),
            TapRefusal::NotReadingLine
        );
        s.tap_click(Selection::at(t, lines[1], Station::Unit(2)))
            .unwrap();
        s.tap_set_target(TapTarget::Reading).unwrap();
        assert_eq!(s.selection().station, Station::Reading(2));
        assert_eq!(
            s.tap_click(Selection::at(t, lines[2], Station::Head))
                .unwrap_err(),
            TapRefusal::NotReadingLine
        );
        // 換回逐字：同一個單位
        s.tap_set_target(TapTarget::Word).unwrap();
        assert_eq!(s.selection().station, Station::Unit(2));
    }

    #[test]
    fn kana_pieces_follow_the_segmenting_rules() {
        use crate::edit::actions::pieces;
        // 拗音、促音併前；有漢字的整串一段（沒有讀音的漢字當一站，tap-flow §2.7 K-3）
        assert_eq!(pieces("しょけい"), vec!["しょ", "け", "い"]);
        assert_eq!(pieces("かった"), vec!["かっ", "た"]);
        assert_eq!(pieces("漢字"), vec!["漢字"]);
        assert_eq!(pieces(""), vec![""]);
    }

    /// 讀音只蓋到漢字時，後面的助詞和重切切得一樣：看得到前面那個漢字（同一個單位裡，或前一個單位的最後一個字）。
    #[test]
    fn particles_after_a_kanji_with_a_reading_are_cut_like_the_line() {
        use crate::edit::actions::{kana_stops, reading_stop_text, set_piece_rules};
        let rules = crate::segment::Rules {
            vowel_long: true,
            vowel_pair: true,
            ..crate::segment::Rules::default()
        };
        let texts = |text: &str| -> Vec<String> {
            let s = session(text);
            let line = &s.document().main_track().unwrap().lines[0];
            set_piece_rules(rules);
            let out = kana_stops(line)
                .into_iter()
                .map(|k| reading_stop_text(line, k))
                .collect();
            set_piece_rules(crate::segment::Rules::default());
            out
        };
        let one = texts("[00:01.00]空がいる\n@Ruby1=空,そら\n");
        assert_eq!(one, ["そ", "ら", "が", "い", "る"]);
        let two = texts("[00:01.00]<00:01.00>空<00:01.50>がいる\n@Ruby1=空,そら\n");
        assert_eq!(two, ["そ", "ら", "が", "い", "る"]);
        // 使用者合併成一個單位的、重切時算同一個詞的：一個單位一站，不再拆開
        let merged = texts("[00:01.00]<00:01.00>ね<00:01.50>がい\n");
        assert_eq!(merged, ["ね", "がい"]);
        let twice = texts("[00:01.00]<00:01.00>はい<00:01.50>はい\n");
        assert_eq!(twice, ["はい", "はい"]);
        // 附在單位上的標點、空格不算
        let mark = texts("[00:01.00]<00:01.00>はい<00:01.50>はい、<00:02.00>ね\n");
        assert_eq!(mark, ["はい", "はい", "ね"]);
        let space = texts("[00:01.00]<00:01.00>ね<00:01.50>がい <00:02.00>ね\n");
        assert_eq!(space, ["ね", "がい", "ね"]);
        // 前面沒有字：是一個詞的開頭
        assert_eq!(
            texts("[00:01.00]はい空\n@Ruby1=空,そら\n"),
            ["はい", "そ", "ら"]
        );
    }

    /// 照全假名打點（tap-flow §2.7）：共用主行的行與獨立的行各一套。
    #[test]
    fn kana_target_writes_the_kana_and_the_unit_together() {
        let ms = |n: u32| crate::ir::Ms::new(n);
        let mut s = session(std::str::from_utf8(DUAL).unwrap());
        let lines = main_lines(&s);
        let t = s.document().main_track().unwrap().id;
        s.tap_enter(TapTarget::Kana, true).unwrap();
        // 第 1 行（共用主行）：か、ん、じ、の、ほ、ん、行尾
        assert_eq!(here(&s), (0, Station::Kana(0)));
        let mut seen = vec![s.selection().station];
        for _ in 0..6 {
            s.tap_move(TapMove::Next).unwrap();
            seen.push(s.selection().station);
        }
        assert_eq!(
            seen,
            vec![
                Station::Kana(0),
                Station::Kana(1),
                Station::Kana(2),
                Station::Kana(3),
                Station::Kana(4),
                Station::Kana(5),
                Station::KanaEnd
            ]
        );
        let info = |s: &Session| s.tap_info().unwrap();
        // か＝第 1 個單位的第一站（連同行頭）；ん 不是單位的第一站
        s.tap_click(Selection::at(t, lines[0], Station::Kana(0)))
            .unwrap();
        assert_eq!(info(&s).coupled, Some(Station::Unit(0)));
        assert!(info(&s).with_head);
        // 共用主行的行、讀音從第一個字開始：第一段不另存，只寫單位的開始與行頭
        s.tap_stamp(1100, true).unwrap();
        let l = &s.document().main_track().unwrap().lines[0];
        assert_eq!((l.start, l.words[0].start), (ms(1100), ms(1100)));
        assert_eq!(l.words[0].readings[0].segments[0].start, None);
        // ん：只寫讀音的那一段
        assert_eq!(s.selection().station, Station::Kana(1));
        assert_eq!(info(&s).coupled, None);
        s.tap_stamp(1250, true).unwrap();
        let l = &s.document().main_track().unwrap().lines[0];
        assert_eq!(l.words[0].readings[0].segments[1].start, ms(1250));
        assert_eq!(l.words[0].start, ms(1100));
        // の（沒有讀音、第 2 個單位的第一站）：只寫單位的開始，不建讀音
        s.tap_click(Selection::at(t, lines[0], Station::Kana(3)))
            .unwrap();
        assert_eq!(info(&s).coupled, Some(Station::Unit(1)));
        s.tap_stamp(1520, true).unwrap();
        let l = &s.document().main_track().unwrap().lines[0];
        assert_eq!(l.words[1].start, ms(1520));
        assert!(l.words[1].readings.is_empty());
        // 行尾：共用主行的行只有行的結束
        s.tap_click(Selection::at(t, lines[0], Station::KanaEnd))
            .unwrap();
        s.tap_stamp(2600, true).unwrap();
        let l = &s.document().main_track().unwrap().lines[0];
        assert_eq!((l.end, l.reading_end), (ms(2600), None));
        assert!(crate::validate::check_structure(s.document()).is_empty());

        // 第 2 行（假名行時間獨立）：はな、が、さ、く、行尾
        let before = s.document().main_track().unwrap().lines[1].clone();
        assert_eq!(
            s.kana_stations(t, lines[1]).unwrap().0.len(),
            4,
            "はな、が、さ、く"
        );
        s.tap_click(Selection::at(t, lines[1], Station::Kana(0)))
            .unwrap();
        // 第一站：單位、行頭、讀音的第一段三樣一起寫
        s.tap_stamp(3050, true).unwrap();
        let l = &s.document().main_track().unwrap().lines[1];
        assert_eq!(
            (
                l.start,
                l.words[0].start,
                l.words[0].readings[0].segments[0].start
            ),
            (ms(3050), ms(3050), ms(3050))
        );
        // く（沒有讀音、不是單位的第一站）：建只存時間的讀音，單位不動
        s.tap_click(Selection::at(t, lines[1], Station::Kana(3)))
            .unwrap();
        assert_eq!(info(&s).coupled, None);
        s.tap_stamp(4200, true).unwrap();
        let l = &s.document().main_track().unwrap().lines[1];
        let r = l.words[2].readings.last().unwrap();
        assert_eq!((r.text.as_str(), r.segments[0].start), ("く", ms(4200)));
        assert_eq!(l.words[2].start, before.words[2].start);
        // 行尾：行的結束連同假名行的行尾
        assert_eq!(s.selection().station, Station::KanaEnd);
        s.tap_stamp(4600, true).unwrap();
        let l = &s.document().main_track().unwrap().lines[1];
        assert_eq!((l.end, l.reading_end), (ms(4600), ms(4600)));
        assert!(crate::validate::check_structure(s.document()).is_empty());
        // 一站一個復原步驟：三步復原回到原樣
        for _ in 0..3 {
            s.undo().unwrap();
        }
        assert_eq!(s.document().main_track().unwrap().lines[1], before);
        // 微調與清除作用在同一組
        s.tap_click(Selection::at(t, lines[1], Station::Kana(0)))
            .unwrap();
        s.tap_stamp(3050, false).unwrap();
        s.apply_time(TimeAction::Nudge {
            station: Station::Kana(0),
            delta: 10,
        })
        .unwrap();
        let l = &s.document().main_track().unwrap().lines[1];
        assert_eq!(
            (
                l.start,
                l.words[0].start,
                l.words[0].readings[0].segments[0].start
            ),
            (ms(3060), ms(3060), ms(3060))
        );
        s.apply_time(TimeAction::Clear {
            station: Station::Kana(0),
        })
        .unwrap();
        let l = &s.document().main_track().unwrap().lines[1];
        assert_eq!(l.words[0].start, None);
        assert!(l.words[0].readings[0].segments.is_empty());
        // 換打點對象時游標的對應：逐字的第 3 個單位 → 那個單位的第一站；假名 → 逐字回到所屬的單位
        s.tap_set_target(TapTarget::Word).unwrap();
        s.tap_click(Selection::at(t, lines[0], Station::Unit(2)))
            .unwrap();
        s.tap_set_target(TapTarget::Kana).unwrap();
        assert_eq!(s.selection().station, Station::Kana(4));
        s.tap_move(TapMove::Next).unwrap();
        s.tap_set_target(TapTarget::Word).unwrap();
        assert_eq!(s.selection().station, Station::Unit(2));
    }

    #[test]
    fn split_stamp_cuts_the_first_beat_and_stamps_it_in_one_step() {
        // 逐字打點時切出游標那一格的第一拍並蓋章，游標停在剩下的部分；切開與蓋章算同一步
        let mut s = session(
            "[00:01.00]<00:01.00>たいよう<00:03.00>
",
        );
        let t = s.document().main_track().unwrap().id;
        let l0 = main_lines(&s)[0];
        s.tap_enter(TapTarget::Word, true).unwrap();
        s.tap_click(Selection::at(t, l0, Station::Unit(0))).unwrap();
        let (_, st) = s.tap_split_stamp(1100, true).unwrap();
        let words = &s.document().tracks[0].lines[0].words;
        assert_eq!(
            words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>(),
            ["た", "いよう"]
        );
        assert_eq!(words[0].start.map(crate::ir::Ms::get), Some(1100));
        assert_eq!(st.at.station, Station::Unit(0));
        assert_eq!(s.selection.station, Station::Unit(1), "游標停在剩下的部分");
        // 再按一次：「い」切出來
        s.tap_split_stamp(1500, true).unwrap();
        assert_eq!(
            s.document().tracks[0].lines[0]
                .words
                .iter()
                .map(|w| w.text.as_str())
                .collect::<Vec<_>>(),
            ["た", "い", "よう"]
        );
        // 一次復原回到上一下之前（切開與蓋章一起）
        s.undo().unwrap();
        assert_eq!(
            s.document().tracks[0].lines[0]
                .words
                .iter()
                .map(|w| w.text.as_str())
                .collect::<Vec<_>>(),
            ["た", "いよう"]
        );
        // 只剩一拍時就是一般的蓋章
        s.tap_click(Selection::at(t, l0, Station::Unit(0))).unwrap();
        s.tap_split_stamp(1050, true).unwrap();
        assert_eq!(s.document().tracks[0].lines[0].words.len(), 2);
        assert!(crate::validate::check_structure(s.document()).is_empty());
    }

    #[test]
    fn splitting_a_reading_segment_keeps_the_time_on_the_first_part() {
        // 合併的反操作：第二段「しゃこう」在 2 個字之後切 → 「しゃ」留時間、「こう」沒有時間；
        // 切在「ゃ」前面擋下（拗音要跟著前一個字）；切點在頭尾不切。第一段不存時間（共用的行，讀音從第一個字起）
        let mut s = session("[00:01.00]<00:01.00>火社交<00:03.00>\n");
        let t = s.document().main_track().unwrap().id;
        let l0 = main_lines(&s)[0];
        let mut doc = s.document().clone();
        let seg = |text: &str, ms: Option<u32>| crate::ir::Segment {
            text: text.into(),
            start: ms.and_then(crate::ir::Ms::new),
        };
        doc.tracks[0].lines[0].words[0].readings = vec![crate::ir::Reading {
            text: "かしゃこう".into(),
            base: None,
            span: 1,
            segments: vec![seg("か", None), seg("しゃこう", Some(1200))],
        }];
        s.doc = doc;
        let segs = |s: &Session| {
            s.document().main_track().unwrap().lines[0].words[0].readings[0]
                .segments
                .iter()
                .map(|x| (x.text.clone(), x.start.map(crate::ir::Ms::get)))
                .collect::<Vec<_>>()
        };
        s.select(Selection::at(t, l0, Station::Kana(1)));
        use crate::edit::session::ReadingRefusal;
        assert_eq!(s.reading_split(1).unwrap_err(), ReadingRefusal::BadSplit);
        assert_eq!(s.reading_split(0).unwrap_err(), ReadingRefusal::Unchanged);
        assert_eq!(s.reading_split(4).unwrap_err(), ReadingRefusal::Unchanged);
        s.reading_split(2).unwrap();
        assert_eq!(
            segs(&s),
            vec![
                ("か".to_string(), None),
                ("しゃ".to_string(), Some(1200)),
                ("こう".to_string(), None)
            ]
        );
        assert_eq!(s.selection().station, Station::Kana(1));
        let diags = crate::validate::check_structure(s.document());
        assert!(diags.is_empty(), "{diags:?}");
        // 一次復原回去
        s.undo().unwrap();
        assert_eq!(
            segs(&s),
            vec![
                ("か".to_string(), None),
                ("しゃこう".to_string(), Some(1200))
            ]
        );
    }

    #[test]
    fn merging_reading_segments_keeps_the_first_time() {
        // 選到「い」按合併下一段 → 不會跨到下一份讀音；選到「さ」合併下一段 → 「さい」留 さ 的時間
        let mut s = session("[00:01.00]<00:01.00>最高<00:02.00>潮<00:03.00>\n");
        let t = s.document().main_track().unwrap().id;
        let l0 = main_lines(&s)[0];
        let mut doc = s.document().clone();
        let seg = |text: &str, ms: Option<u32>| crate::ir::Segment {
            text: text.into(),
            start: ms.and_then(crate::ir::Ms::new),
        };
        doc.tracks[0].lines[0].words[0].readings = vec![crate::ir::Reading {
            text: "さいこう".into(),
            base: None,
            span: 1,
            segments: vec![
                seg("さ", None),
                seg("い", Some(1200)),
                seg("こう", Some(1500)),
            ],
        }];
        s.doc = doc;
        s.select(Selection::at(t, l0, Station::Kana(0)));
        let (_, lost) = s.reading_merge(false).unwrap();
        assert_eq!(lost, 1);
        let segs = |s: &Session| {
            s.document().main_track().unwrap().lines[0].words[0].readings[0]
                .segments
                .iter()
                .map(|x| (x.text.clone(), x.start.map(crate::ir::Ms::get)))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            segs(&s),
            vec![("さい".to_string(), None), ("こう".to_string(), Some(1500))]
        );
        assert_eq!(s.selection().station, Station::Kana(0));
        // 一次復原回去
        s.undo().unwrap();
        assert_eq!(segs(&s).len(), 3);
        // 和前一段合併
        s.select(Selection::at(t, l0, Station::Kana(2)));
        s.reading_merge(true).unwrap();
        assert_eq!(
            segs(&s),
            vec![("さ".to_string(), None), ("いこう".to_string(), Some(1200))]
        );
        // 最後一段沒有下一段、第一段沒有前一段
        s.select(Selection::at(t, l0, Station::Kana(1)));
        assert_eq!(
            s.reading_merge(false).unwrap_err(),
            crate::edit::session::ReadingRefusal::Unchanged
        );
        s.select(Selection::at(t, l0, Station::Kana(0)));
        assert_eq!(
            s.reading_merge(true).unwrap_err(),
            crate::edit::session::ReadingRefusal::Unchanged
        );
    }

    #[test]
    fn diagnostic_places_point_at_the_reading_segment() {
        // 驗證的「跳至」：診斷指到讀音的某一段時，Place 帶那一段的站序
        let mut s = session("[00:01.00]<00:01.00>最高<00:02.00>潮<00:03.00>\n");
        let t = s.document().main_track().unwrap().id;
        let l0 = main_lines(&s)[0];
        let mut doc = s.document().clone();
        let seg = |text: &str| crate::ir::Segment {
            text: text.into(),
            start: None,
        };
        doc.tracks[0].lines[0].words[0].readings = vec![crate::ir::Reading {
            text: "さいこう".into(),
            base: None,
            span: 1,
            segments: vec![seg("さい"), seg("こう")],
        }];
        let w0 = doc.tracks[0].lines[0].words[0].id;
        s.doc = doc;
        let at = |reading: Option<u32>, segment: Option<u32>| crate::diag::Location {
            track: Some(t),
            line: Some(l0),
            word: Some(w0),
            reading,
            segment,
            ..crate::diag::Location::default()
        };
        assert_eq!(s.place(&at(Some(0), Some(1))).kana, Some(1));
        assert_eq!(s.place(&at(Some(0), None)).kana, Some(0));
        // 只指到單位：不帶
        assert_eq!(s.place(&at(None, None)).kana, None);
        // 不存在的段
        assert_eq!(s.place(&at(Some(0), Some(5))).kana, None);
    }

    #[test]
    fn kana_target_keeps_an_unsplit_reading_as_one_stop_when_asked() {
        // 還沒分段的讀音一份一站；蓋到時不切成一拍一拍
        let mut s = session(
            "[00:01.00]<00:01.00>処刑<00:02.00>
",
        );
        let t = s.document().main_track().unwrap().id;
        let l0 = main_lines(&s)[0];
        let mut doc = s.document().clone();
        doc.tracks[0].lines[0].words[0].readings = vec![crate::ir::Reading {
            text: "しょけい".into(),
            base: None,
            span: 1,
            segments: Vec::new(),
        }];
        doc.tracks[0].lines[0].reading_timing = crate::ir::ReadingTiming::Independent;
        s.doc = doc;
        s.tap_set_whole_readings(true);
        let got = s.kana_stations(t, l0).unwrap().0;
        assert_eq!(
            got.iter().map(|x| x.1.as_str()).collect::<Vec<_>>(),
            vec!["しょけい"]
        );
        s.tap_enter(TapTarget::Kana, true).unwrap();
        s.tap_stamp(1100, true).unwrap();
        let r = &s.document().tracks[0].lines[0].words[0].readings[0];
        assert_eq!(
            r.segments
                .iter()
                .map(|x| (x.text.as_str(), x.start.map(crate::ir::Ms::get)))
                .collect::<Vec<_>>(),
            vec![("しょけい", Some(1100))],
            "整份一段"
        );
        assert!(crate::validate::check_structure(s.document()).is_empty());
        s.tap_set_whole_readings(false);
    }

    #[test]
    fn kana_target_splits_a_reading_only_when_stamped() {
        let ms = |n: u32| crate::ir::Ms::new(n);
        let mut s = session("[00:01.00]<00:01.00>処刑<00:02.00>\n");
        let t = s.document().main_track().unwrap().id;
        let l0 = main_lines(&s)[0];
        // 讀音還沒分段（合成）：しょ｜け｜い 三站
        let mut doc = s.document().clone();
        doc.tracks[0].lines[0].words[0].readings = vec![crate::ir::Reading {
            text: "しょけい".into(),
            base: None,
            span: 1,
            segments: Vec::new(),
        }];
        s.doc = doc;
        s.rebuild_rows();
        let got = s.kana_stations(t, l0).unwrap().0;
        assert_eq!(
            got.iter().map(|x| x.1.as_str()).collect::<Vec<_>>(),
            vec!["しょ", "け", "い"]
        );
        s.tap_enter(TapTarget::Kana, true).unwrap();
        s.tap_click(Selection::at(t, l0, Station::Kana(1))).unwrap();
        // 進入與移動都不改文件
        assert!(
            s.document().tracks[0].lines[0].words[0].readings[0]
                .segments
                .is_empty()
        );
        s.tap_stamp(1300, true).unwrap();
        let r = &s.document().tracks[0].lines[0].words[0].readings[0];
        assert_eq!(
            r.segments
                .iter()
                .map(|x| (x.text.as_str(), x.start))
                .collect::<Vec<_>>(),
            vec![("しょ", None), ("け", ms(1300)), ("い", None)]
        );
        // 切段和那一下算同一步
        s.undo().unwrap();
        assert!(
            s.document().tracks[0].lines[0].words[0].readings[0]
                .segments
                .is_empty()
        );
        assert!(crate::validate::check_structure(s.document()).is_empty());
    }
}
