//! 讀音的樁（打樁模式；只存在專案檔）。
//!
//! - **還沒分段的讀音**：樁＝讀音裡的切點，只是「打點時照這裡切」的記號——不寫進歌詞檔，存在專案檔的
//!   `work.reading_stakes`；打樁、拿掉樁各是一個復原步驟（和原文的樁一樣 Ctrl+Z 退得回來）。打點對象 3、4 的站序與蓋章照樁切
//!   （`actions::set_reading_stakes`，比「一份一站」優先）；蓋到之後讀音真的分段，樁就用不到了。
//! - **已經分段的讀音**：在一段的中間打樁＝把那一段切成兩段（後面那一段還沒有時間）；在兩段的交界打樁＝
//!   和前一段合併（後面那一段的時間拿掉）。這兩種會改文件，算一個復原步驟。

use super::Session;
use crate::edit::history::{Step, StepLabel, TrackPatch};
use crate::ir::{Id, Segment};

/// 做不了的原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StakeRefusal {
    ReadOnly,
    /// 指到的行、單位、讀音不在
    NoReading,
    /// 切點不在讀音的字中間（第一個字之前、最後一個字之後）
    BadPlace,
}

/// 打一根樁的結果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StakeEffect {
    /// 還沒分段的讀音：加了一根、拿掉一根
    Added,
    Removed,
    /// 已經分段的讀音：切開一段、和前一段合併（`lost`＝拿掉的時間數）
    Split,
    Merged {
        lost: usize,
    },
}

/// 一份讀音的切點（顯示用）：（單位, 第幾份讀音, 切點〔字數〕, 是不是已經分段〔分段的交界〕）。
pub type ReadingCuts = (usize, usize, Vec<usize>, bool);

/// 暫存標籤的值（暫定 PV-141）：LRC 寫得出的最大時間 99:59.99（標籤座標，毫秒）。
/// 一般的歌不會用到，重開時等於它的標籤一律認成樁。
pub const STAKE_TAG_MS: u32 = 5_999_990;

/// 這一行有逐字時間（第一個以外的單位有開始，或有行尾、單位的結束）：只有這種行的「沒有時間的單位」才是樁
/// （只有行頭時間的行，單位本來就沒有時間）。
fn word_timed(l: &crate::ir::Line) -> bool {
    l.words.iter().skip(1).any(|w| w.start.is_some())
        || l.end.is_some()
        || l.words.iter().any(|w| w.end.is_some())
}

/// 匯出用的副本：沒有時間的單位、讀音的樁、還沒有時間的讀音段寫成暫存標籤（[`STAKE_TAG_MS`]）。
pub(crate) fn with_stake_tags(
    doc: &crate::ir::Document,
    stakes: &crate::project::ReadingStakes,
) -> crate::ir::Document {
    let tag = crate::ir::Ms::new(STAKE_TAG_MS);
    let mut d = doc.clone();
    for t in &mut d.tracks {
        if !matches!(
            t.role,
            crate::ir::TrackRole::Main | crate::ir::TrackRole::Simultaneous
        ) {
            continue;
        }
        for l in &mut t.lines {
            if l.kind != crate::ir::LineKind::Lyric || !word_timed(l) {
                continue;
            }
            for (k, w) in l.words.iter_mut().enumerate() {
                if k > 0 && w.start.is_none() {
                    w.start = tag;
                }
                let id = w.id;
                for (r, rd) in w.readings.iter_mut().enumerate() {
                    if rd.segments.is_empty() {
                        if let Some(parts) = stakes
                            .get(&(id, r))
                            .and_then(|c| crate::edit::actions::split_at_cuts(&rd.text, c))
                        {
                            rd.segments = parts
                                .into_iter()
                                .enumerate()
                                .map(|(i, text)| Segment {
                                    text,
                                    start: if i == 0 { None } else { tag },
                                })
                                .collect();
                        }
                    } else {
                        for s in rd.segments.iter_mut().skip(1) {
                            if s.start.is_none() {
                                s.start = tag;
                            }
                        }
                    }
                }
            }
        }
    }
    d
}

/// 讀進來的文件：等於暫存標籤的時間拿掉（單位的邊界、讀音的分段留著；回傳拿掉了幾個）。
pub(crate) fn clear_stake_tags(doc: &mut crate::ir::Document) -> usize {
    let mut n = 0;
    let is_tag = |m: Option<crate::ir::Ms>| m.is_some_and(|m| m.get() == STAKE_TAG_MS);
    for t in &mut doc.tracks {
        for l in &mut t.lines {
            for w in &mut l.words {
                if is_tag(w.start) {
                    w.start = None;
                    n += 1;
                }
                for rd in &mut w.readings {
                    for s in &mut rd.segments {
                        if is_tag(s.start) {
                            s.start = None;
                            n += 1;
                        }
                    }
                }
            }
        }
    }
    n
}

impl Session {
    /// 把這個文件的樁交給站序計算（每次會算站序之前叫；同一條執行緒可能有別的文件）。
    pub fn sync_stakes(&self) {
        crate::edit::actions::set_reading_stakes(&self.reading_stakes);
    }

    /// 這一行每一份讀音的切點：已經分段的是段的交界，還沒分段、有樁的是樁。
    #[must_use]
    pub fn reading_cuts(&self, track: Id, line: Id) -> Vec<ReadingCuts> {
        let Some((ti, li)) = self.locate(track, line) else {
            return Vec::new();
        };
        let l = &self.doc.tracks[ti].lines[li];
        let mut out = Vec::new();
        for (w, word) in l.words.iter().enumerate() {
            for (r, rd) in word.readings.iter().enumerate() {
                if rd.segments.is_empty() {
                    if let Some(c) = self.reading_stakes.get(&(word.id, r)) {
                        let n = rd.text.chars().count();
                        let cuts: Vec<usize> =
                            c.iter().copied().filter(|&x| x > 0 && x < n).collect();
                        if !cuts.is_empty() {
                            out.push((w, r, cuts, false));
                        }
                    }
                } else {
                    let mut at = 0;
                    let mut cuts = Vec::new();
                    for s in &rd.segments[..rd.segments.len() - 1] {
                        at += s.text.chars().count();
                        cuts.push(at);
                    }
                    out.push((w, r, cuts, true));
                }
            }
        }
        out
    }

    /// 讀音的時間清掉、段跟著沒了之後，把原本的分段留成樁（重打時站數不變），併進最後那一步。`before`：清之前的行；
    /// `cuts`：那時的切點（[`Session::reading_cuts`]）。
    pub(super) fn keep_cuts_as_stakes(
        &mut self,
        track: Id,
        before: &crate::ir::Line,
        cuts: &[ReadingCuts],
    ) {
        let Some((ti, li)) = self.locate(track, before.id) else {
            return;
        };
        let old = self.reading_stakes.clone();
        // 原本整份一段的也記（切點是空的）：關掉「一份一站」時才不會變成一個假名一站
        for (w, r, at, _) in cuts.iter().filter(|c| c.3) {
            let now = self.doc.tracks[ti].lines[li].words.get(*w);
            let (Some(was), Some(now)) = (before.words.get(*w), now) else {
                continue;
            };
            // 只存時間的讀音整份拿掉了，後面的往前遞補：照順序對
            let mut j = 0;
            for (i, x) in was.readings.iter().enumerate().take(r + 1) {
                let same = now
                    .readings
                    .get(j)
                    .is_some_and(|y| (&y.text, y.base, y.span) == (&x.text, x.base, x.span));
                if i == *r && same && now.readings[j].segments.is_empty() {
                    self.reading_stakes.insert((now.id, j), at.clone());
                }
                j += usize::from(same);
            }
        }
        if self.reading_stakes != old {
            let new = self.reading_stakes.clone();
            self.history
                .amend_last(|s| s.stakes = Some(Box::new((old, new))));
            self.sync_stakes();
            self.rebuild_rows();
        }
    }

    /// 在第 `w` 個單位第 `r` 份讀音的第 `at` 個字之前打一根樁（已經有就拿掉；見模組說明）。
    pub fn toggle_reading_stake(
        &mut self,
        track: Id,
        line: Id,
        w: usize,
        r: usize,
        at: usize,
    ) -> Result<(super::ChangeSet, StakeEffect), StakeRefusal> {
        if self.read_only().is_some() {
            return Err(StakeRefusal::ReadOnly);
        }
        let (ti, li) = self.locate(track, line).ok_or(StakeRefusal::NoReading)?;
        let before = self.doc.tracks[ti].lines[li].clone();
        let word = before.words.get(w).ok_or(StakeRefusal::NoReading)?;
        let rd = word.readings.get(r).ok_or(StakeRefusal::NoReading)?;
        let n = rd.text.chars().count();
        if at == 0 || at >= n {
            return Err(StakeRefusal::BadPlace);
        }
        if rd.segments.is_empty() {
            let key = (word.id, r);
            let old = self.reading_stakes.clone();
            let cuts = self.reading_stakes.entry(key).or_default();
            let effect = match cuts.binary_search(&at) {
                Ok(i) => {
                    cuts.remove(i);
                    StakeEffect::Removed
                }
                Err(i) => {
                    cuts.insert(i, at);
                    StakeEffect::Added
                }
            };
            if cuts.is_empty() {
                self.reading_stakes.remove(&key);
            }
            self.history.push(Step {
                label: StepLabel {
                    kind: "reading_stake",
                    at: Some((track, line, Some(w))),
                    value: None,
                    count: 1,
                },
                patches: Vec::new(),
                meta: None,
                singers: None,
                tracks: None,
                settings: None,
                stakes: Some(Box::new((old, self.reading_stakes.clone()))),
                source: None,
                before: self.selection,
                after: self.selection,
            });
            self.sync_stakes();
            self.revision += 1;
            self.rebuild_rows();
            return Ok((self.change_set(vec![line], false), effect));
        }
        // 已經分段：找 at 落在哪一段
        let mut after = before.clone();
        let segs = &mut after.words[w].readings[r].segments;
        let mut start = 0;
        let mut effect = None;
        for k in 0..segs.len() {
            let len = segs[k].text.chars().count();
            if at == start && k > 0 {
                // 交界：和前一段合併
                let gone = segs.remove(k);
                segs[k - 1].text.push_str(&gone.text);
                effect = Some(StakeEffect::Merged {
                    lost: usize::from(gone.start.is_some()),
                });
                break;
            }
            if at > start && at < start + len {
                // 一段的中間：切成兩段，後面那一段還沒有時間
                let chars: Vec<char> = segs[k].text.chars().collect();
                let cut = at - start;
                let head: String = chars[..cut].iter().collect();
                let tail: String = chars[cut..].iter().collect();
                segs[k].text = head;
                segs.insert(
                    k + 1,
                    Segment {
                        text: tail,
                        start: None,
                    },
                );
                effect = Some(StakeEffect::Split);
                break;
            }
            start += len;
        }
        let effect = effect.ok_or(StakeRefusal::BadPlace)?;
        self.doc.tracks[ti].lines[li] = after.clone();
        self.history.push(Step {
            label: StepLabel {
                kind: "reading_stake",
                at: Some((track, line, Some(w))),
                value: None,
                count: 1,
            },
            patches: vec![TrackPatch::changed(
                track,
                vec![(line, before, after)],
                None,
            )],
            meta: None,
            singers: None,
            tracks: None,
            settings: None,
            stakes: None,
            source: None,
            before: self.selection,
            after: self.selection,
        });
        self.revision += 1;
        self.rebuild_rows();
        Ok((self.change_set(vec![line], false), effect))
    }

    /// 讀進來時：分了段但全部沒有時間的讀音（暫存標籤拿掉後剩下的）改成樁、分段拿掉。
    pub(super) fn adopt_untimed_segments(&mut self) {
        for t in &mut self.doc.tracks {
            for l in &mut t.lines {
                for w in &mut l.words {
                    let id = w.id;
                    for (r, rd) in w.readings.iter_mut().enumerate() {
                        if rd.segments.len() > 1 && rd.segments.iter().all(|s| s.start.is_none()) {
                            let mut at = 0;
                            let mut cuts = Vec::new();
                            for s in &rd.segments[..rd.segments.len() - 1] {
                                at += s.text.chars().count();
                                cuts.push(at);
                            }
                            rd.segments.clear();
                            self.reading_stakes.insert((id, r), cuts);
                        }
                    }
                }
            }
        }
        self.sync_stakes();
    }

    /// 存進專案檔的樁：單位還在、那份讀音還沒分段、切點還合理的才留。
    pub(super) fn stakes_for_project(&self) -> crate::project::ReadingStakes {
        let mut out = crate::project::ReadingStakes::new();
        for t in &self.doc.tracks {
            for l in &t.lines {
                for w in &l.words {
                    for (r, rd) in w.readings.iter().enumerate() {
                        if !rd.segments.is_empty() {
                            continue;
                        }
                        if let Some(c) = self.reading_stakes.get(&(w.id, r))
                            && crate::edit::actions::split_at_cuts(&rd.text, c).is_some()
                        {
                            out.insert((w.id, r), c.clone());
                        }
                    }
                }
            }
        }
        out
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::edit::open::{OpenRequest, open_lyrics};
    use crate::edit::selection::{Selection, Station};
    use crate::edit::session::TapTarget;
    use crate::plugins::host::{Host, NoCalls};
    use crate::settings::Settings;

    // 合成的歌詞（不是任何歌）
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

    fn with_reading(s: &mut Session, text: &str) -> (Id, Id) {
        let mut doc = s.document().clone();
        doc.tracks[0].lines[0].words[0].readings = vec![crate::ir::Reading {
            text: text.into(),
            base: None,
            span: 1,
            segments: Vec::new(),
        }];
        s.doc = doc;
        s.rebuild_rows();
        let t = s.document().main_track().unwrap();
        (t.id, t.lines[0].id)
    }

    fn texts(s: &Session, t: Id, l: Id) -> Vec<String> {
        s.kana_stations(t, l)
            .unwrap()
            .0
            .into_iter()
            .map(|x| x.1)
            .collect()
    }

    #[test]
    fn stakes_split_an_unsegmented_reading_and_go_into_the_project() {
        let mut s = session("[00:01.00]<00:01.00>最高潮<00:03.00>\n");
        let (t, l) = with_reading(&mut s, "さいこうちょう");
        s.tap_set_whole_readings(true);
        assert_eq!(texts(&s, t, l), vec!["さいこうちょう"]);
        assert!(!s.dirty());
        let (_, e) = s.toggle_reading_stake(t, l, 0, 0, 2).unwrap();
        assert_eq!(e, StakeEffect::Added);
        s.toggle_reading_stake(t, l, 0, 0, 4).unwrap();
        // 一份一站的設定開著，有樁照樁
        assert_eq!(texts(&s, t, l), vec!["さい", "こう", "ちょう"]);
        assert_eq!(s.reading_cuts(t, l), vec![(0, 0, vec![2, 4], false)]);
        assert!(s.dirty());
        // 拿掉一根
        let (_, e) = s.toggle_reading_stake(t, l, 0, 0, 4).unwrap();
        assert_eq!(e, StakeEffect::Removed);
        assert_eq!(texts(&s, t, l), vec!["さい", "こうちょう"]);
        s.toggle_reading_stake(t, l, 0, 0, 4).unwrap();
        // 不合理的位置
        assert_eq!(
            s.toggle_reading_stake(t, l, 0, 0, 0).unwrap_err(),
            StakeRefusal::BadPlace
        );
        assert_eq!(
            s.toggle_reading_stake(t, l, 0, 0, 7).unwrap_err(),
            StakeRefusal::BadPlace
        );
        // 專案檔：存進 work.reading_stakes、重開還在，不寫進歌詞檔
        let bytes = s.project_bytes().unwrap();
        let calls = NoCalls;
        let host = Host::new(std::iter::empty(), &calls);
        let back = Session::from_project(
            crate::edit::open::open_project(&host, &Settings::default(), &bytes).unwrap(),
        );
        assert_eq!(back.reading_cuts(t, l), vec![(0, 0, vec![2, 4], false)]);
        assert!(!back.dirty());
        // 打點：照樁切段、蓋章
        s.select(Selection::at(t, l, Station::Kana(0)));
        s.tap_enter(TapTarget::Kana, true).unwrap();
        s.tap_stamp(1000, true).unwrap();
        s.tap_stamp(1500, true).unwrap();
        let segs: Vec<String> = s.document().main_track().unwrap().lines[0].words[0].readings[0]
            .segments
            .iter()
            .map(|x| x.text.clone())
            .collect();
        assert_eq!(segs, vec!["さい", "こう", "ちょう"]);
    }

    #[test]
    fn shift_tap_in_kana_cuts_the_first_mora_then_stamps() {
        // 邊打樁邊蓋：照全假名打點時 Shift＋打點鍵把游標那一站的第一拍切出來再蓋，一步復原
        let mut s = session("[00:01.00]<00:01.00>最高潮<00:03.00>\n");
        let (t, l) = with_reading(&mut s, "さいこうちょう");
        s.tap_set_whole_readings(true);
        s.select(Selection::at(t, l, Station::Kana(0)));
        s.tap_enter(TapTarget::Kana, true).unwrap();
        s.tap_split_stamp(1000, true).unwrap();
        assert_eq!(texts(&s, t, l), vec!["さ", "いこうちょう"]);
        s.tap_split_stamp(1200, true).unwrap();
        assert_eq!(texts(&s, t, l), vec!["さ", "い", "こうちょう"]);
        s.undo().unwrap();
        assert_eq!(texts(&s, t, l), vec!["さ", "いこうちょう"]);
        s.undo().unwrap();
        assert_eq!(texts(&s, t, l), vec!["さいこうちょう"]);
        assert!(s.reading_cuts(t, l).is_empty());
    }

    #[test]
    fn unsegmented_stakes_are_undoable() {
        // 還沒分段的讀音打樁、拿掉樁都進復原歷史
        let mut s = session("[00:01.00]<00:01.00>最高潮<00:03.00>\n");
        let (t, l) = with_reading(&mut s, "さいこうちょう");
        assert!(!s.dirty());
        s.toggle_reading_stake(t, l, 0, 0, 2).unwrap();
        s.toggle_reading_stake(t, l, 0, 0, 4).unwrap();
        assert_eq!(s.reading_cuts(t, l), vec![(0, 0, vec![2, 4], false)]);
        let cs = s.undo().unwrap();
        assert!(cs.lines.contains(&l));
        assert_eq!(s.reading_cuts(t, l), vec![(0, 0, vec![2], false)]);
        s.undo().unwrap();
        assert!(s.reading_cuts(t, l).is_empty());
        assert!(!s.dirty());
        s.redo().unwrap();
        assert_eq!(s.reading_cuts(t, l), vec![(0, 0, vec![2], false)]);
        assert!(s.dirty());
        // 打點的站序跟著（復原後交回站序計算）
        s.undo().unwrap();
        s.tap_set_whole_readings(true);
        assert_eq!(texts(&s, t, l), vec!["さいこうちょう"]);
    }

    #[test]
    fn stake_tags_round_trip_through_an_lrc() {
        // 開關打開時，沒有時間的單位與讀音的樁寫成 99:59.99；重開時認回成樁。關著時照舊
        let mut s = session(
            "[00:01.00]<00:01.00>最高<00:02.00>潮<00:03.00>
",
        );
        let (t, l) = with_reading(&mut s, "さいこう");
        s.toggle_reading_stake(t, l, 0, 0, 2).unwrap();
        // 「潮」的時間清掉＝原文的樁（單位的邊界、沒有時間）
        s.select(Selection::at(t, l, Station::Unit(1)));
        s.apply_time(crate::edit::actions::TimeAction::Clear {
            station: Station::Unit(1),
        })
        .unwrap();
        let calls = NoCalls;
        let host = Host::new(std::iter::empty(), &calls);
        let write = |s: &Session, on: bool| {
            let (out, _) = s
                .export(
                    &host,
                    &Settings::default(),
                    &crate::plugins::host::Found::Builtin(crate::formats::FormatId::A2),
                    &crate::edit::session::ExportChoice {
                        stake_tags: on,
                        ..Default::default()
                    },
                )
                .unwrap();
            String::from_utf8(out.files[0].bytes.clone()).unwrap()
        };
        let plain = write(&s, false);
        assert!(!plain.contains("99:59.99"), "{plain}");
        let staked = write(&s, true);
        assert!(staked.contains("<99:59.99>潮"), "{staked}");
        assert!(staked.contains("99:59.99"), "{staked}");
        // 重開：邊界與讀音的樁都回來，沒有 99:59.99 的時間
        let back = session(&staked);
        let bt = back.document().main_track().unwrap();
        let bl = &bt.lines[0];
        assert_eq!(
            bl.words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>(),
            ["最高", "潮"]
        );
        assert_eq!(bl.words[1].start, None);
        assert_eq!(
            back.reading_cuts(bt.id, bl.id),
            vec![(0, 0, vec![2], false)]
        );
    }

    #[test]
    fn stakes_on_a_segmented_reading_split_and_merge_in_one_step() {
        let mut s = session("[00:01.00]<00:01.00>最高潮<00:03.00>\n");
        let (t, l) = with_reading(&mut s, "さいこうちょう");
        let mut doc = s.document().clone();
        let seg = |text: &str, ms: Option<u32>| Segment {
            text: text.into(),
            start: ms.and_then(crate::ir::Ms::new),
        };
        doc.tracks[0].lines[0].words[0].readings[0].segments =
            vec![seg("さいこう", None), seg("ちょう", Some(2000))];
        s.doc = doc;
        s.rebuild_rows();
        // 段的中間：切開
        let (_, e) = s.toggle_reading_stake(t, l, 0, 0, 2).unwrap();
        assert_eq!(e, StakeEffect::Split);
        assert_eq!(s.reading_cuts(t, l), vec![(0, 0, vec![2, 4], true)]);
        // 交界：合併（後面那一段的時間拿掉）
        let (_, e) = s.toggle_reading_stake(t, l, 0, 0, 4).unwrap();
        assert_eq!(e, StakeEffect::Merged { lost: 1 });
        assert_eq!(s.reading_cuts(t, l), vec![(0, 0, vec![2], true)]);
        s.undo().unwrap();
        s.undo().unwrap();
        assert_eq!(s.reading_cuts(t, l), vec![(0, 0, vec![4], true)]);
    }
}
