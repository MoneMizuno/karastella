//! 分割單位…（tap-flow §5.2；Qt 版 `segmenting.py` 的 `SplitDialog`、`SplitStrip`）。
//!
//! - 選到的單位的字之間是分割點（字的邊界，核心的 `segment::split_points`）：點一下或空白鍵切換，左右鍵移動游標；可以選好幾個。
//! - 單位有讀音、選的分割點跨過它時：預設「整份讀音跨兩段（不切讀音）」；不勾就要在讀音上選一樣多個分割點（PV-45）。
//!   共用主行的行裡，後段讀音的第一個假名有時間時多一個「留著」（改成假名行時間獨立）。好幾份讀音同時跨過：只能整份跨兩段。
//! - 套用：核心的 `SegAction::Split`（之後和其他切分一樣：不必看的直接套用、要看的先開影響預覽）。
//! - 選到的是一段讀音（照全假名打點的站，兩個字以上）：同一個對話框改成分割讀音段（合併讀音段的反操作），
//!   前段留時間、後段沒有時間。
//!
//! - 鍵盤：Tab 在文字列與讀音列之間切換（讀音列出現時），左右鍵、空白鍵作用在那一列。
//!
//! 和 Qt 版不同：沒選的分割點畫細線（Qt 版是虛線）。

use std::collections::BTreeSet;

use karastella_core::edit::selection::{Selection, Station};
use karastella_core::edit::session::{ReadingCut, ReadingRefusal, SegAction, Session};
use karastella_core::ir::Id;

/// 一份讀音：（讀音, 親文字在單位裡的開頭, 結尾〔純量值〕, 有時間的假名的位置）。
type Reading = (String, usize, usize, Vec<usize>);

fn ts(s: &str) -> String {
    crate::tc("Segmenting", "", s)
}

/// 位元組位置 → 純量值位置。
fn char_index(text: &str, byte: usize) -> usize {
    text.get(..byte).map_or(0, |p| p.chars().count())
}

/// 讀音每兩個字之間都可以切（位元組位置）。
fn points_of(text: &str) -> Vec<usize> {
    text.char_indices()
        .map(|(i, _)| i)
        .filter(|&i| i > 0)
        .collect()
}

/// 以分割點切開的每一段。
fn pieces(text: &str, points: &[usize]) -> Vec<String> {
    let mut cuts = vec![0];
    cuts.extend_from_slice(points);
    cuts.push(text.len());
    cuts.windows(2)
        .map(|w| text.get(w[0]..w[1]).unwrap_or("").to_string())
        .collect()
}

/// 畫面要的東西。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct View {
    pub pieces: Vec<String>,
    pub gaps: Vec<(bool, bool)>,
    pub result: String,
    pub whole: bool,
    pub whole_enabled: bool,
    pub reading_shown: bool,
    pub rpieces: Vec<String>,
    pub rgaps: Vec<(bool, bool)>,
    pub on_reading: bool,
    pub keep_shown: bool,
    pub note: String,
    pub can_apply: bool,
}

/// 對話框的狀態。
#[derive(Clone, Debug)]
pub struct Split {
    pub text: String,
    points: Vec<usize>,
    chosen: BTreeSet<usize>,
    caret: usize,
    existing: Option<i64>,
    readings: Vec<Reading>,
    shared: bool,
    pub whole: bool,
    rtext: String,
    rpoints: Vec<usize>,
    rchosen: BTreeSet<usize>,
    /// 讀音列的游標、鍵盤是不是在讀音列
    rcaret: usize,
    on_reading: bool,
    pub keep: bool,
    /// 分割的是一段讀音（不是單位）
    pub kana: bool,
    /// 開對話框時選到的位置與文件的版本（對話框不擋主視窗，套用前要對一次）
    at: (Selection, u64),
}

/// 選到的是一段可以分割的讀音（兩個字以上）時：（文字, 有效時間）；其餘 None（Qt 版 `kana_segment`）。
fn kana_segment(s: &Session, track: Id, line: Id) -> Option<(String, Option<i64>)> {
    let Station::Kana(k) = s.selection().station else {
        return None;
    };
    let (_, text, at, _) = s
        .kana_stations(track, line)
        .and_then(|(list, _)| list.into_iter().nth(k))?;
    (text.chars().count() >= 2).then_some((text, at))
}

/// 「分割單位」能不能按（同 Qt 版 `segmenting.update_enabled`：選到的單位有分割點；沒選到單位時照行頭，同 [`Split::from_session`]）。
/// 每一格（33 ms）都會問：只找那一個單位、不建分割狀態。
#[must_use]
pub fn can_split(s: &Session) -> bool {
    let sel = s.selection();
    let Some((t, l)) = sel.line else {
        return false;
    };
    if matches!(sel.station, Station::Kana(_)) {
        return kana_segment(s, t, l).is_some();
    }
    let unit = match sel.station {
        Station::Unit(i) => i,
        Station::Head => 0,
        _ => return false,
    };
    s.document()
        .tracks
        .iter()
        .find(|x| x.id == t)
        .and_then(|x| x.lines.iter().find(|x| x.id == l))
        .and_then(|x| x.words.get(unit))
        .is_some_and(|w| !karastella_core::segment::split_points(&w.text).is_empty())
}

impl Split {
    /// 選到的單位（沒選到單位時照行頭，和 Qt 版一樣是第一個）；回傳狀態與「第 N 行第 K 個」。沒有可以分割的點時 None。
    #[must_use]
    pub fn from_session(s: &Session) -> Option<(Split, String)> {
        let sel = s.selection();
        let (t, l) = sel.line?;
        let number = s
            .row_of(t, l)
            .and_then(|i| s.row_view(i))
            .map(|v| crate::studio_table::row_of(&v, None).number.to_string())
            .unwrap_or_default();
        if let Some((text, existing)) = kana_segment(s, t, l) {
            return Some((
                Split {
                    points: points_of(&text),
                    text,
                    chosen: BTreeSet::new(),
                    caret: 0,
                    existing,
                    readings: Vec::new(),
                    shared: true,
                    whole: true,
                    rtext: String::new(),
                    rpoints: Vec::new(),
                    rchosen: BTreeSet::new(),
                    rcaret: 0,
                    on_reading: false,
                    keep: true,
                    kana: true,
                    at: (sel, s.revision()),
                },
                ts("第 {0} 行").replace("{0}", &number),
            ));
        }
        let unit = match sel.station {
            Station::Unit(i) => i,
            Station::Head => 0,
            _ => return None,
        };
        let line = s
            .document()
            .tracks
            .iter()
            .find(|x| x.id == t)?
            .lines
            .iter()
            .find(|x| x.id == l)?;
        let w = line.words.get(unit)?;
        let points = karastella_core::segment::split_points(&w.text);
        if points.is_empty() {
            return None;
        }
        let offset = karastella_core::time::offset_of(s.document());
        let len = w.text.chars().count();
        let mut readings = Vec::new();
        for r in &w.readings {
            let (a, b) = match r.base {
                Some(b) if r.span <= 1 => (b.from as usize, b.to as usize),
                Some(b) => (b.from as usize, len),
                None => (0, len),
            };
            let base: String = w.text.chars().skip(a).take(b - a).collect();
            if r.span <= 1 && base == r.text {
                continue;
            }
            let mut timed = Vec::new();
            let mut at = 0;
            for seg in &r.segments {
                if seg.start.is_some() {
                    timed.push(at);
                }
                at += seg.text.chars().count();
            }
            readings.push((r.text.clone(), a, b, timed));
        }
        let place = ts("第 {0} 行第 {1} 個")
            .replace("{0}", &number)
            .replace("{1}", &(unit + 1).to_string());
        let rtext = readings.first().map(|r| r.0.clone()).unwrap_or_default();
        Some((
            Split {
                text: w.text.clone(),
                rpoints: points_of(&rtext),
                rtext,
                points,
                chosen: BTreeSet::new(),
                caret: 0,
                existing: w.start.map(|m| i64::from(m.get()) + offset),
                readings,
                shared: line.reading_timing == karastella_core::ir::ReadingTiming::Shared,
                whole: true,
                rchosen: BTreeSet::new(),
                rcaret: 0,
                on_reading: false,
                keep: true,
                kana: false,
                at: (sel, s.revision()),
            },
            place,
        ))
    }

    /// 上方說明一行。
    #[must_use]
    pub fn info(&self, place: &str) -> String {
        let (timed, plain) = if self.kana {
            (
                "讀音段：「{0}」（{1}，已有時間 {2}）",
                "讀音段：「{0}」（{1}）",
            )
        } else {
            ("單位：「{0}」（{1}，已有時間 {2}）", "單位：「{0}」（{1}）")
        };
        match self.existing {
            Some(ms) => crate::tf(
                "Segmenting",
                timed,
                &[&self.text, place, &crate::studio_table::time_text(ms)],
            ),
            None => crate::tf("Segmenting", plain, &[&self.text, place]),
        }
    }

    /// 套用前：文件在開著的時候改過就不能照原本的分割點切（回 false）；只是換了選取時換回原本那一個。
    pub fn return_to(&self, s: &mut Session) -> bool {
        if s.revision() != self.at.1 {
            return false;
        }
        if s.selection() != self.at.0 {
            s.select(self.at.0);
        }
        s.selection() == self.at.0
    }

    /// 分割讀音段：選了好幾個分割點時從後面往前切（每一刀一個復原步驟；PV-365）。
    /// 回傳切了幾刀，與停下來的原因（切點會把要跟著前一個字的字切開時）。
    pub fn split_kana(&self, s: &mut Session) -> (usize, Option<ReadingRefusal>) {
        let mut done = 0;
        for &p in self.chosen.iter().rev() {
            if let Err(why) = s.reading_split(char_index(&self.text, p)) {
                return (done, Some(why));
            }
            done += 1;
        }
        (done, None)
    }

    #[must_use]
    pub fn has_reading(&self) -> bool {
        !self.readings.is_empty()
    }

    /// 切換第 `i` 個分割點（上面那一條）。
    pub fn toggle(&mut self, i: usize) {
        if let Some(&p) = self.points.get(i) {
            self.caret = i;
            if !self.chosen.remove(&p) {
                self.chosen.insert(p);
            }
        }
    }

    /// 切換讀音的第 `i` 個分割點。
    pub fn rtoggle(&mut self, i: usize) {
        if let Some(&p) = self.rpoints.get(i) {
            self.rcaret = i;
            self.on_reading = true;
            if !self.rchosen.remove(&p) {
                self.rchosen.insert(p);
            }
        }
    }

    /// 鍵：`"left"`、`"right"`、`"space"`、`"tab"`（在文字列與讀音列之間切換；沒有讀音列時不收）。回傳有沒有收下。
    pub fn key(&mut self, k: &str) -> bool {
        let last = |n: usize| n.saturating_sub(1);
        match (k, self.on_reading) {
            ("tab", _) => {
                if !self.cutting() {
                    return false;
                }
                self.on_reading = !self.on_reading;
            }
            ("left", false) => self.caret = self.caret.saturating_sub(1),
            ("right", false) => self.caret = (self.caret + 1).min(last(self.points.len())),
            ("space", false) => self.toggle(self.caret),
            ("left", true) => self.rcaret = self.rcaret.saturating_sub(1),
            ("right", true) => self.rcaret = (self.rcaret + 1).min(last(self.rpoints.len())),
            ("space", true) => self.rtoggle(self.rcaret),
            _ => return false,
        }
        true
    }

    /// 讀音列出現了：有一份讀音跨過分割點、而且要切它。
    fn cutting(&self) -> bool {
        self.crossed().len() == 1 && !self.whole
    }

    /// 選的分割點跨過的讀音：（讀音, 跨到幾個, 有時間的假名位置）。
    fn crossed(&self) -> Vec<(String, usize, Vec<usize>)> {
        let cuts: Vec<usize> = self
            .chosen
            .iter()
            .map(|&p| char_index(&self.text, p))
            .collect();
        self.readings
            .iter()
            .filter_map(|(text, a, b, timed)| {
                let n = cuts.iter().filter(|&&c| *a < c && c < *b).count();
                (n > 0).then(|| (text.clone(), n, timed.clone()))
            })
            .collect()
    }

    /// 讀音的分割點（純量值）；整份跨兩段或沒有讀音時 None。
    fn reading_cuts(&self) -> Option<Vec<usize>> {
        if self.readings.is_empty() || self.whole {
            return None;
        }
        Some(
            self.rchosen
                .iter()
                .map(|&p| char_index(&self.rtext, p))
                .collect(),
        )
    }

    /// 算畫面（讀音的分割條跟著跨過的那一份換；Qt 版 `_reading_ok`、`_preview`）。
    pub fn view(&mut self) -> View {
        let crossed = self.crossed();
        let many = crossed.len() > 1;
        if many {
            self.whole = true;
        }
        let cutting = !crossed.is_empty() && !self.whole;
        if !cutting {
            self.on_reading = false;
        }
        let (mut keep_shown, mut note, mut ok) = (false, String::new(), true);
        if many {
            note = ts("多份讀音跨越分割點：目前版本僅能整份跨兩段。");
        } else if cutting {
            let (text, need, timed) = &crossed[0];
            if self.rtext != *text {
                self.rtext.clone_from(text);
                self.rpoints = points_of(text);
                self.rchosen.clear();
            }
            let cuts = self.reading_cuts().unwrap_or_default();
            let stranded = self.shared && cuts.iter().any(|c| timed.contains(c));
            keep_shown = stranded;
            if cuts.len() == *need {
                if stranded {
                    note = ts(
                        "後段讀音的第一個假名有時間，與主行共用時無處可放：未勾選即捨棄（套用前會列出）。",
                    );
                }
            } else {
                note = ts("讀音也必須選取 {0} 個分割點（目前 {1} 個）。")
                    .replace("{0}", &need.to_string())
                    .replace("{1}", &cuts.len().to_string());
                ok = false;
            }
        }
        let chosen: Vec<usize> = self.chosen.iter().copied().collect();
        let result = if chosen.is_empty() {
            ts("結果：（尚未選取分割點）")
        } else {
            let parts: String = pieces(&self.text, &chosen)
                .iter()
                .enumerate()
                .map(|(k, p)| {
                    let ms = if k == 0 { self.existing } else { None };
                    ts("［{0} {1}］").replace("{0}", p).replace(
                        "{1}",
                        &ms.map_or("—".to_string(), crate::studio_table::time_text),
                    )
                })
                .collect();
            ts("結果：{0}").replace("{0}", &parts)
        };
        View {
            pieces: pieces(&self.text, &self.points),
            gaps: self
                .points
                .iter()
                .enumerate()
                .map(|(i, p)| (self.chosen.contains(p), !self.on_reading && i == self.caret))
                .collect(),
            result,
            whole: self.whole,
            whole_enabled: !crossed.is_empty() && !many,
            reading_shown: cutting,
            rpieces: pieces(&self.rtext, &self.rpoints),
            rgaps: self
                .rpoints
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    (
                        self.rchosen.contains(p),
                        self.on_reading && i == self.rcaret,
                    )
                })
                .collect(),
            on_reading: self.on_reading,
            keep_shown,
            note,
            can_apply: !chosen.is_empty() && ok,
        }
    }

    /// 套用的動作。
    #[must_use]
    pub fn action(&self) -> SegAction {
        SegAction::Split {
            at: self.chosen.iter().copied().collect(),
            reading: self.reading_cuts().map(|cuts| ReadingCut {
                cuts,
                keep: self.keep,
            }),
        }
    }
}

/// 把狀態填進畫面。
pub fn fill(dlg: &crate::StudioSplitDialog, v: &View) {
    use slint::{ModelRc, SharedString, VecModel};
    let strs = |x: &[String]| {
        ModelRc::new(VecModel::from(
            x.iter()
                .map(|s| SharedString::from(s.as_str()))
                .collect::<Vec<_>>(),
        ))
    };
    let gaps = |x: &[(bool, bool)]| {
        ModelRc::new(VecModel::from(
            x.iter()
                .map(|&(chosen, caret)| crate::SplitGap { chosen, caret })
                .collect::<Vec<_>>(),
        ))
    };
    dlg.set_pieces(strs(&v.pieces));
    dlg.set_gaps(gaps(&v.gaps));
    dlg.set_result(v.result.as_str().into());
    dlg.set_whole(v.whole);
    dlg.set_whole_enabled(v.whole_enabled);
    dlg.set_reading_shown(v.reading_shown);
    dlg.set_on_reading(v.on_reading);
    dlg.set_rpieces(strs(&v.rpieces));
    dlg.set_rgaps(gaps(&v.rgaps));
    dlg.set_keep_shown(v.keep_shown);
    dlg.set_note(v.note.as_str().into());
    dlg.set_can_apply(v.can_apply);
}

/// 分割讀音段之後狀態列的字（`cuts` 刀）。
#[must_use]
pub fn kana_done_text(cuts: usize) -> String {
    if cuts == 1 {
        ts("分割了讀音段：後段沒有時間，等打點（Ctrl+Z 復原）。")
    } else {
        crate::tf(
            "Segmenting",
            "分割了讀音段（{0} 刀）：後段沒有時間，等打點（每一刀 Ctrl+Z 復原一次）。",
            &[&cuts.to_string()],
        )
    }
}

/// 固定的字（`kana`＝分割的是一段讀音）。
pub fn texts(dlg: &crate::StudioSplitDialog, kana: bool) {
    dlg.set_window_title(
        ts(if kana {
            "分割讀音段"
        } else {
            "分割單位"
        })
        .into(),
    );
    // 勾選框與按鈕的字留著助記符（KCheck／KButton 畫面拿掉「&」、Alt＋字母按得到）
    dlg.set_whole_text(ts("整份讀音跨兩段（不切讀音）(&W)").into());
    dlg.set_keep_text(ts("後段讀音第一個假名的時間：改為假名行時間獨立並保留(&K)").into());
    dlg.set_hint(ts("←／→ 移動　Space 切換分割點　Enter 套用　Esc 取消").into());
    dlg.set_apply_text(ts("套用(&A)").into());
    dlg.set_cancel_text(ts("取消").into());
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn split_is_enabled_only_on_units_with_a_split_point() {
        use karastella_core::edit::open::{OpenRequest, open_lyrics};
        use karastella_core::edit::selection::Selection;
        use karastella_core::plugins::host::{Host, NoCalls};
        let bytes = b"[00:01.00]<00:01.00>\xe3\x81\x82<00:02.00>\xe3\x81\x82\xe3\x82\x8a\xe3\x81\x8c\xe3\x81\xa8\xe3\x81\x86<00:03.00>\n".to_vec();
        let calls = NoCalls;
        let host = Host::new(std::iter::empty(), &calls);
        let opened = open_lyrics(
            &host,
            &karastella_core::settings::Settings::default(),
            &OpenRequest {
                bytes: bytes.clone(),
                ext: "lrc".into(),
                ..OpenRequest::default()
            },
        )
        .expect("開得起來");
        let mut s = Session::from_opened(opened, bytes);
        let (t, l) = {
            let tr = &s.document().tracks[0];
            (tr.id, tr.lines[0].id)
        };
        // 一個字的單位（行頭也照第一個單位）不能分割；五個字的可以；沒選到行不能
        s.select(Selection::at(t, l, Station::Unit(0)));
        assert!(!can_split(&s));
        s.select(Selection::at(t, l, Station::Head));
        assert!(!can_split(&s));
        s.select(Selection::at(t, l, Station::Unit(1)));
        assert!(can_split(&s));
        assert_eq!(can_split(&s), Split::from_session(&s).is_some());
    }

    fn plain_split(text: &str) -> Split {
        Split {
            text: text.into(),
            points: karastella_core::segment::split_points(text),
            chosen: BTreeSet::new(),
            caret: 0,
            existing: Some(12_800),
            readings: Vec::new(),
            shared: true,
            whole: true,
            rtext: String::new(),
            rpoints: Vec::new(),
            rchosen: BTreeSet::new(),
            rcaret: 0,
            on_reading: false,
            keep: true,
            kana: false,
            at: (Selection::default(), 0),
        }
    }

    #[test]
    fn a_reading_segment_is_split_from_the_back_and_only_the_first_piece_keeps_its_time() {
        use karastella_core::edit::open::{OpenRequest, open_lyrics};
        use karastella_core::edit::selection::Selection;
        use karastella_core::plugins::host::{Host, NoCalls};
        let bytes = "[00:01:00]今日[00:02:00]\n@Ruby1=今日,きょう\n"
            .as_bytes()
            .to_vec();
        let calls = NoCalls;
        let host = Host::new(std::iter::empty(), &calls);
        let opened = open_lyrics(
            &host,
            &karastella_core::settings::Settings::default(),
            &OpenRequest {
                bytes: bytes.clone(),
                ext: "lrc".into(),
                ..OpenRequest::default()
            },
        )
        .expect("開得起來");
        let mut s = Session::from_opened(opened, bytes);
        let (t, l) = {
            let tr = &s.document().tracks[0];
            (tr.id, tr.lines[0].id)
        };
        s.select(Selection::at(t, l, Station::Kana(0)));
        let stations = s.kana_stations(t, l).unwrap().0;
        assert_eq!(can_split(&s), stations[0].1.chars().count() >= 2);
        let Some((mut d, place)) = Split::from_session(&s) else {
            return;
        };
        assert!(d.kana && !d.has_reading());
        assert!(d.info(&place).contains(&stations[0].1));
        // 開著的時候改選別的：套用前換回原本那一段；文件改過就不切
        s.select(Selection::at(t, l, Station::Head));
        assert!(d.return_to(&mut s));
        assert_eq!(s.selection().station, Station::Kana(0));
        // 每兩個字之間都可以切
        assert_eq!(d.view().gaps.len(), stations[0].1.chars().count() - 1);
        let last = d.view().gaps.len() - 1;
        d.toggle(last);
        let before = s.kana_stations(t, l).unwrap().0.len();
        let (cuts, why) = d.split_kana(&mut s);
        if why.is_none() {
            assert_eq!(cuts, 1);
            let after = s.kana_stations(t, l).unwrap().0;
            assert_eq!(after.len(), before + 1);
            assert_eq!(after[1].2, None, "後段沒有時間");
            assert!(!d.return_to(&mut s), "文件改過了");
            assert!(s.undo().is_some());
            assert_eq!(s.kana_stations(t, l).unwrap().0.len(), before);
        }
    }

    #[test]
    fn choose_points_with_keys_and_the_result_keeps_the_time_on_the_first_piece() {
        let mut s = plain_split("ありがとう");
        assert!(!s.view().can_apply);
        assert!(s.key("right"));
        assert!(s.key("space"));
        let v = s.view();
        assert!(v.can_apply);
        assert_eq!(v.gaps.iter().filter(|g| g.0).count(), 1);
        assert!(
            v.result.contains("あり")
                && v.result.contains("00:12.800")
                && v.result.contains("がとう")
        );
        assert_eq!(
            s.action(),
            SegAction::Split {
                at: vec![6],
                reading: None
            }
        );
        assert!(!s.key("x"));
    }

    #[test]
    fn crossing_a_reading_asks_for_the_same_number_of_reading_cuts() {
        let mut s = plain_split("漢字");
        s.readings = vec![("かんじ".into(), 0, 2, vec![0, 2])];
        s.rtext = "かんじ".into();
        s.rpoints = points_of("かんじ");
        s.toggle(0);
        // 預設整份跨兩段：可以套用
        assert!(s.view().can_apply);
        s.whole = false;
        let v = s.view();
        assert!(v.reading_shown && !v.can_apply);
        s.rtoggle(1); // かん｜じ
        let v = s.view();
        assert!(v.can_apply);
        assert!(v.keep_shown); // じ 有時間、共用主行
        assert_eq!(
            s.action(),
            SegAction::Split {
                at: vec![3],
                reading: Some(ReadingCut {
                    cuts: vec![2],
                    keep: true
                })
            }
        );
    }
}
