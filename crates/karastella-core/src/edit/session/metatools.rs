//! 曲目資訊的驗證與工具（metadata-and-info-block §2–§4；diagnostics §9、§11；studio-ui §2.2「曲目資訊 ▸」）。
//!
//! - **驗證**（驗證面板）：`meta.title_mismatch`（標題與資訊區塊的顯示標題都有值、比較用的寫法不同——去掉「」『』與頭尾
//!   空白、NFKC、英文不分大小寫）；`meta.missing_artist_album`（讀入來源是 LRC 系列、檔案裡沒有演唱者或專輯的標籤）；
//!   `text.legacy_marker`（行的文字、讀音文字、對不齊的整行假名、假名行的原文 `reading_raw` 裡有舊檔的臨時記號；一行一條）。
//! - **由資訊區塊補齊 ar／al**：演唱者從資訊區塊辨識出的「歌手」製作資訊拆開（照讀檔的演唱者分隔符）；專輯資訊區塊裡沒有，
//!   不補（寫明）。實際的改值走「編輯曲目資訊」的同步規則。
//! - **清除舊檔標記**（metadata-and-info-block §3；authoring-conventions §6.5）：行的文字照改字的規則拿掉記號（時間跟著字，
//!   整個單位只有記號時那個單位的時間會丟，列出）；讀音文字、整行假名裡的記號也拿掉（段跟著調整，空掉的段的時間列出）；
//!   `reading_raw` 裡有記號的行拿掉 `reading_raw_basis`（假名行不再照原樣寫出）。一律先給你看；一個復原步驟。
//!   工具永不寫入任何記號（臨時記號不升格為標準）。

use super::Session;
use crate::diag::{Diagnostic, Location, Severity};
use crate::edit::history::{self, Step, StepLabel};
use crate::ir::{CreditRole, Document, Id, Line, LineKind, Segment, TagOrigin, TrackRole};
use crate::segment::Rules;

/// 清除舊檔標記的一行。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LegacyItem {
    pub track: Id,
    pub line: Id,
    pub before: String,
    pub after: String,
    /// 丟掉的單位時間
    pub lost: usize,
    /// 丟掉的讀音逐字時間
    pub reading_lost: usize,
    /// 拿掉了 `reading_raw_basis`
    pub raw_basis: bool,
    /// 在切分記號的位置切開了哪裡（`after` 的位元組位置）
    pub cuts: Vec<usize>,
}

impl LegacyItem {
    /// 改後的文字；切開的地方寫「｜」。
    #[must_use]
    pub fn after_shown(&self) -> String {
        let mut out = String::with_capacity(self.after.len() + self.cuts.len() * 3);
        let mut from = 0;
        for &c in &self.cuts {
            out.push_str(&self.after[from..c]);
            out.push('｜');
            from = c;
        }
        out.push_str(&self.after[from..]);
        out
    }
}

/// 清除舊檔標記的試算。
#[derive(Clone, Debug)]
pub struct LegacyPlan {
    pub revision: u64,
    pub items: Vec<LegacyItem>,
    doc: Document,
}

impl LegacyPlan {
    #[must_use]
    pub fn lost(&self) -> usize {
        self.items.iter().map(|i| i.lost + i.reading_lost).sum()
    }
}

/// 做不了的原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LegacyRefusal {
    ReadOnly,
    /// 沒有舊檔標記
    NoMarkers,
    Stale,
}

fn strip(s: &str, markers: &[char]) -> String {
    s.chars().filter(|c| !markers.contains(c)).collect()
}

/// 切分記號 `boundary` 在拿掉所有記號之後的文字裡是第幾個位元組（頭尾的不算、不重複）。
fn cut_points(s: &str, markers: &[char], boundary: char) -> Vec<usize> {
    let (mut at, mut out) = (0usize, Vec::new());
    for c in s.chars() {
        if c == boundary {
            out.push(at);
        } else if !markers.contains(&c) {
            at += c.len_utf8();
        }
    }
    out.dedup();
    out.retain(|&p| p > 0 && p < at);
    out
}

/// 在整行文字的這些位置切開單位（已經是單位邊界的、不能切的略過）；回傳真的切開的位置。
fn split_at(line: &mut Line, cuts: &[usize], alloc: &mut dyn FnMut() -> Id) -> Vec<usize> {
    let mut done = Vec::new();
    // 從後面切起，前面的位置不受影響
    for &cut in cuts.iter().rev() {
        let mut start = 0;
        let hit = line.words.iter().enumerate().find_map(|(i, w)| {
            let from = start;
            start += w.text.len();
            (from < cut && cut < start).then_some((i, cut - from))
        });
        if let Some((i, k)) = hit
            && let Ok(r) = crate::edit::seg::split(line, i, &[k], alloc)
        {
            *line = r.line;
            done.push(cut);
        }
    }
    done.reverse();
    done
}

fn has(s: &str, markers: &[char]) -> Option<char> {
    s.chars().find(|c| markers.contains(c))
}

/// 段裡的記號拿掉；空掉的段，開始併給下一段沒有開始的（沒有就算丟）。回傳（新的段, 丟的時間數）。
fn strip_segments(segs: &[Segment], markers: &[char]) -> (Vec<Segment>, usize) {
    let mut out: Vec<Segment> = Vec::new();
    let mut lost = 0;
    for s in segs {
        let text = strip(&s.text, markers);
        if text.is_empty() {
            lost += usize::from(s.start.is_some());
            continue;
        }
        out.push(Segment {
            text,
            start: s.start,
        });
    }
    (out, lost)
}

impl Session {
    /// 曲目資訊與舊檔標記的驗證（驗證面板）。`markers`：設定的臨時記號（`[legacy] space_markers` 與 `boundary_marker`）。
    #[must_use]
    pub fn meta_checks(&self, markers: &[char]) -> Vec<Diagnostic> {
        let mut out = Vec::new();
        let m = &self.doc.meta;
        if let (Some(t), Some(d)) = (&m.title, &m.title_display)
            && crate::recognize::info::title_key(t) != crate::recognize::info::title_key(d)
        {
            out.push(
                Diagnostic::new(
                    Severity::Info,
                    "meta.title_mismatch",
                    "the title differs from the display title",
                )
                .arg("title", t.as_str())
                .arg("display", d.as_str()),
            );
        }
        let lrc_family = matches!(
            self.doc.source.as_ref().map(|s| s.format.as_str()),
            Some("a2" | "spec" | "dot" | "simple")
        );
        if lrc_family {
            let tagged = |lrc: &str, spec: &str| {
                m.tags.iter().any(|t| {
                    (t.origin == TagOrigin::Lrc && t.key.eq_ignore_ascii_case(lrc))
                        || (t.origin == TagOrigin::Spec && t.key.eq_ignore_ascii_case(spec))
                })
            };
            let missing = match (tagged("ar", "Artist"), tagged("al", "Album")) {
                (true, true) => None,
                (false, true) => Some("artist"),
                (true, false) => Some("album"),
                (false, false) => Some("both"),
            };
            if let Some(x) = missing {
                out.push(
                    Diagnostic::new(
                        Severity::Info,
                        "meta.missing_artist_album",
                        "no artist or album tag",
                    )
                    .arg("missing", x),
                );
            }
        }
        if !markers.is_empty() {
            for t in &self.doc.tracks {
                for l in &t.lines {
                    if l.kind != LineKind::Lyric {
                        continue;
                    }
                    let text: String = l.words.iter().map(|w| w.text.as_str()).collect();
                    let found = has(&text, markers)
                        .or_else(|| {
                            l.words
                                .iter()
                                .flat_map(|w| w.readings.iter())
                                .find_map(|r| has(&r.text, markers))
                        })
                        .or_else(|| {
                            l.reading_unaligned
                                .as_ref()
                                .and_then(|u| has(&u.text, markers))
                        })
                        .or_else(|| {
                            // 假名行的原文：照原樣寫出時（有 reading_raw_basis）才算
                            if l.format_attrs.contains_key("reading_raw_basis") {
                                l.format_attrs
                                    .get("reading_raw")
                                    .and_then(|r| has(r, markers))
                            } else {
                                None
                            }
                        });
                    if let Some(c) = found {
                        out.push(
                            Diagnostic::new(
                                Severity::Info,
                                "text.legacy_marker",
                                "a legacy marker is in the text",
                            )
                            .arg("marker", c.to_string().as_str())
                            .at(Location {
                                track: Some(t.id),
                                line: Some(l.id),
                                ..Location::default()
                            }),
                        );
                    }
                }
            }
        }
        out
    }

    /// 由資訊區塊補齊演唱者：資訊區塊辨識出的「歌手」製作資訊，照 `separators` 拆開（沒有時空的）。
    #[must_use]
    pub fn artists_from_info(&self, separators: &[String]) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for c in self
            .doc
            .meta
            .credits
            .iter()
            .filter(|c| c.role == CreditRole::Vocal)
        {
            for a in crate::formats::lrc_read::split_artists(&c.value, separators) {
                if !out.contains(&a) {
                    out.push(a);
                }
            }
        }
        out
    }

    /// 試算清除舊檔標記。`boundary`：切分記號（`markers` 裡的一個），給了就在它的位置切開單位。
    pub fn legacy_plan(
        &mut self,
        markers: &[char],
        boundary: Option<char>,
        rules: &Rules,
    ) -> Result<LegacyPlan, LegacyRefusal> {
        self.legacy_pending = None;
        if self.read_only().is_some() {
            return Err(LegacyRefusal::ReadOnly);
        }
        let mut doc = self.doc.clone();
        let mut next = doc.next_id;
        let mut alloc = || {
            let id = next;
            next = Id::new(id.get().saturating_add(1)).unwrap_or(id);
            id
        };
        let mut items = Vec::new();
        for t in &mut doc.tracks {
            let segmentable = matches!(t.role, TrackRole::Main | TrackRole::Simultaneous);
            for l in &mut t.lines {
                if l.kind != LineKind::Lyric {
                    continue;
                }
                let before: String = l.words.iter().map(|w| w.text.as_str()).collect();
                // 假名行的原文照原樣寫出時（有 reading_raw_basis）才算：原文本身留著，拿掉 basis 就不再寫出
                let raw_hit = l.format_attrs.contains_key("reading_raw_basis")
                    && l.format_attrs
                        .get("reading_raw")
                        .is_some_and(|r| has(r, markers).is_some());
                let reading_hit = l
                    .words
                    .iter()
                    .flat_map(|w| w.readings.iter())
                    .any(|r| has(&r.text, markers).is_some())
                    || l.reading_unaligned
                        .as_ref()
                        .is_some_and(|u| has(&u.text, markers).is_some());
                let text_hit = has(&before, markers).is_some();
                if !(raw_hit || reading_hit || text_hit) {
                    continue;
                }
                let mut item = LegacyItem {
                    track: t.id,
                    line: l.id,
                    before: before.clone(),
                    after: before.clone(),
                    lost: 0,
                    reading_lost: 0,
                    raw_basis: false,
                    cuts: Vec::new(),
                };
                if text_hit {
                    let new = strip(&before, markers);
                    if let Ok(e) =
                        crate::edit::text::edit_text(l, &new, rules, segmentable, &[], &mut alloc)
                    {
                        item.lost += e.losses.len();
                        item.reading_lost +=
                            e.readings_lost.iter().map(|x| x.times.len()).sum::<usize>();
                        *l = e.line;
                        if let Some(b) = boundary.filter(|_| segmentable) {
                            item.cuts = split_at(l, &cut_points(&before, markers, b), &mut alloc);
                        }
                        item.after = new;
                    }
                }
                for w in &mut l.words {
                    let mut kept = Vec::new();
                    for mut r in std::mem::take(&mut w.readings) {
                        if has(&r.text, markers).is_none() {
                            kept.push(r);
                            continue;
                        }
                        r.text = strip(&r.text, markers);
                        let (segs, lost) = strip_segments(&r.segments, markers);
                        item.reading_lost += lost;
                        if r.text.is_empty() {
                            item.reading_lost += segs.iter().filter(|s| s.start.is_some()).count();
                            continue;
                        }
                        r.segments = segs;
                        kept.push(r);
                    }
                    w.readings = kept;
                }
                if let Some(u) = l.reading_unaligned.as_mut()
                    && has(&u.text, markers).is_some()
                {
                    u.text = strip(&u.text, markers);
                    let (segs, lost) = strip_segments(&u.segments, markers);
                    item.reading_lost += lost;
                    u.segments = segs;
                    if u.text.is_empty() {
                        item.reading_lost +=
                            u.segments.iter().filter(|s| s.start.is_some()).count();
                        l.reading_unaligned = None;
                    }
                }
                if raw_hit && l.format_attrs.remove("reading_raw_basis").is_some() {
                    item.raw_basis = true;
                }
                items.push(item);
            }
        }
        doc.next_id = next;
        if items.is_empty() {
            return Err(LegacyRefusal::NoMarkers);
        }
        let plan = LegacyPlan {
            revision: self.revision,
            items,
            doc,
        };
        self.legacy_pending = Some(plan.clone());
        Ok(plan)
    }

    /// 套用最近一次清除舊檔標記的試算；一個復原步驟。
    pub fn legacy_commit(&mut self, revision: u64) -> Result<super::ChangeSet, LegacyRefusal> {
        let plan = self.legacy_pending.take().ok_or(LegacyRefusal::Stale)?;
        if plan.revision != revision || self.revision != revision {
            return Err(LegacyRefusal::Stale);
        }
        let patches = history::diff(&self.doc, &plan.doc);
        let lines: Vec<Id> = patches
            .iter()
            .flat_map(|p| p.lines.iter().map(|x| x.0))
            .collect();
        let next = plan.doc.next_id;
        self.doc = plan.doc;
        self.doc.next_id = next;
        let sel = self.selection;
        self.history.push(Step {
            label: StepLabel {
                kind: "legacy_clear",
                at: None,
                value: None,
                count: lines.len(),
            },
            patches,
            meta: None,
            singers: None,
            tracks: None,
            settings: None,
            stakes: None,
            source: None,
            before: sel,
            after: sel,
        });
        self.revision += 1;
        self.rebuild_rows();
        Ok(self.change_set(lines, false))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::edit::open::{OpenRequest, open_lyrics};
    use crate::ir::{Credit, Ms, Reading};
    use crate::plugins::host::{Host, NoCalls};
    use crate::settings::Settings;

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

    const MARKERS: [char; 3] = ['◆', '■', '➡'];

    fn codes(d: &[Diagnostic]) -> Vec<&str> {
        d.iter().map(|x| x.code.as_str()).collect()
    }

    #[test]
    fn checks_title_artist_album_and_markers() {
        let mut s = session("[ti:Song]\n[al:X]\n[00:01.00]あ◆い\n[00:03.00]う\n");
        s.doc.meta.title_display = Some("「song」".into());
        // 比較用的寫法相同（「」、大小寫）→ 不報
        let d = s.meta_checks(&MARKERS);
        assert_eq!(
            codes(&d),
            ["meta.missing_artist_album", "text.legacy_marker"]
        );
        assert_eq!(
            d[0].args["missing"],
            crate::diag::ArgValue::Str("artist".into())
        );
        s.doc.meta.title_display = Some("Other".into());
        assert!(codes(&s.meta_checks(&MARKERS)).contains(&"meta.title_mismatch"));
        // 記號清單空的：不檢查記號
        assert!(!codes(&s.meta_checks(&[])).contains(&"text.legacy_marker"));
    }

    #[test]
    fn legacy_markers_are_removed_with_times_following_the_text() {
        let mut s =
            session("[00:01.00]<00:01.00>あ<00:01.20>◆<00:01.40>い<00:01.80>\n[00:03.00]う\n");
        // 讀音文字裡也有記號；假名行原文有記號
        {
            let l = &mut s.doc.tracks[0].lines[0];
            l.words[0].readings.push(Reading {
                text: "あ■".into(),
                base: None,
                span: 1,
                segments: vec![
                    Segment {
                        text: "あ".into(),
                        start: None,
                    },
                    Segment {
                        text: "■".into(),
                        start: Ms::new(1100),
                    },
                ],
            });
            l.format_attrs
                .insert("reading_raw".into(), "[00:01.00]あ◆い".into());
            l.format_attrs
                .insert("reading_raw_basis".into(), "v1:x".into());
            s.rebuild_rows();
        }
        let plan = s.legacy_plan(&MARKERS, None, &Rules::default()).unwrap();
        assert_eq!(plan.items.len(), 1);
        let it = &plan.items[0];
        assert_eq!(it.after, "あい");
        // 只有「◆」的單位丟了它的時間；讀音的「■」那一段的時間也丟
        assert_eq!((it.lost, it.reading_lost, it.raw_basis), (1, 1, true));
        s.legacy_commit(plan.revision).unwrap();
        let l = &s.document().tracks[0].lines[0];
        assert_eq!(
            l.words.iter().map(|w| w.text.as_str()).collect::<String>(),
            "あい"
        );
        assert_eq!(l.words[0].readings[0].text, "あ");
        assert!(!l.format_attrs.contains_key("reading_raw_basis"));
        assert_eq!(
            s.legacy_plan(&MARKERS, None, &Rules::default())
                .unwrap_err(),
            LegacyRefusal::NoMarkers
        );
        s.undo().unwrap();
        assert!(
            s.document().tracks[0].lines[0]
                .words
                .iter()
                .any(|w| w.text == "◆")
        );
    }

    /// 切分記號：要的話在它的位置切開單位（後半沒有時間）；頭尾的、已經是邊界的不算；預覽在切開的地方寫「｜」。
    #[test]
    fn boundary_markers_can_split_units() {
        let text = "[00:01.00]<00:01.00>➡あ➡い◆う<00:01.90>え➡<00:02.50>\n";
        let mut s = session(text);
        let words = |s: &Session| {
            s.document().tracks[0].lines[0]
                .words
                .iter()
                .map(|w| (w.text.clone(), w.start.map(Ms::get)))
                .collect::<Vec<_>>()
        };
        let own = |t: &str, ms: Option<u32>| (t.to_string(), ms);
        let plan = s.legacy_plan(&MARKERS, None, &Rules::default()).unwrap();
        assert!(plan.items[0].cuts.is_empty());
        assert_eq!(plan.items[0].after_shown(), "あいうえ");
        let plan = s
            .legacy_plan(&MARKERS, Some('➡'), &Rules::default())
            .unwrap();
        assert_eq!(plan.items[0].cuts, ["あ".len()]);
        assert_eq!(plan.items[0].after_shown(), "あ｜いうえ");
        s.legacy_commit(plan.revision).unwrap();
        assert_eq!(
            words(&s),
            [
                own("あ", Some(1000)),
                own("いう", None),
                own("え", Some(1900))
            ]
        );
        s.undo().unwrap();
        assert_eq!(words(&s).len(), 2);
    }

    #[test]
    fn artists_come_from_vocal_credits() {
        let mut s = session("[00:01.00]あ\n");
        s.doc.meta.credits = vec![
            Credit {
                role: CreditRole::Vocal,
                label: None,
                value: "A、B".into(),
            },
            Credit {
                role: CreditRole::Lyrics,
                label: None,
                value: "L".into(),
            },
        ];
        let seps: Vec<String> = crate::formats::read::DEFAULT_ARTIST_SEPARATORS
            .iter()
            .map(|x| (*x).to_string())
            .collect();
        assert_eq!(s.artists_from_info(&seps), ["A", "B"]);
    }
}
