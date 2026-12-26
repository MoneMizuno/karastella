//! 編輯曲目資訊（design/dialogs §6「編輯曲目資訊」；ir-reference §4.2；metadata-and-info-block §1）。
//!
//! - 欄位：標題、顯示標題、演唱者（可多個）、專輯、credits（角色＋標籤＋值）。結構化欄位直接換成你改的值。
//! - **同步標籤**（ir-reference §4.2）：改值（含清空）的欄位，兩族的標籤（LRC 的 `[ti:]`…、仕様書的 `@Title`…；標題另看
//!   ASS 的 `Title:`）各自的第一個改成新值、清掉 raw；同一個鍵其餘重複的刪掉（列出）。兩族都沒有這個欄位的標籤、而值不是
//!   空的：新增一個——有讀入來源時用來源那一族的鍵（LRC 系列以外的來源、新文件用 LRC 那一族），那一族沒有這個欄位的鍵時
//!   用另一族；兩族都沒有鍵的欄位（顯示標題、作詞以外的 credits）不寫出。新增的放在檔頭、接在原有標籤之後。
//! - 演唱者接回一個標籤值時：用那個標籤目前的值偵測分隔符，偵測不到用 `join`（`[metadata] artist_join_separator`）。
//! - 作詞（credits 裡第一個 lyrics）同步 `[lr:]`（只有 LRC 那一族有鍵）。
//! - 全曲偏移不在這裡（用「全曲偏移」）。一個復原步驟。
//! - 資訊區塊的**顯示行**預設不動（它們有時間）；「一併更新顯示行」（[`Session::meta_plan_with`]）時，一行只換它顯示的那個值：
//!   「標籤：值」換冒號後面的，顯示標題那一行換整行；標籤、冒號與空白照原樣，時間照原地改字的規則。一行寫了好幾項而改後
//!   的值不同、或那一項刪掉了：那一行不動、列出來（[`LineKept`]）。

use super::Session;
use super::seg::SegChange;
use crate::edit::history::{Step, StepLabel, TrackPatch};
use crate::edit::selection::Station;
use crate::edit::text;
use crate::ir::{Credit, CreditRole, Id, Meta, MetaTag, TagOrigin};
use crate::recognize::info::credits_of;
use crate::segment::Rules;

/// 曲目資訊對話框的欄位。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MetaSpec {
    pub title: Option<String>,
    pub title_display: Option<String>,
    pub artists: Vec<String>,
    pub album: Option<String>,
    pub credits: Vec<Credit>,
}

/// 改了的一項：（欄位, 改前, 改後）。
pub type MetaChange = (&'static str, String, String);

/// 顯示行沒有跟著改的原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKept {
    /// 這一行同時寫了好幾項，改後的值不同
    Differ,
    /// 那一項刪掉了（有時間的行不代為刪除）
    Removed,
}

/// 試算的結果。
#[derive(Clone, Debug)]
pub struct MetaPlan {
    pub revision: u64,
    pub changes: Vec<MetaChange>,
    /// 刪掉的重複標籤：（鍵, 值）
    pub removed: Vec<(String, String)>,
    /// 新增的標籤：（鍵, 值）
    pub added: Vec<(String, String)>,
    /// 一併更新的顯示行
    pub lines: Vec<SegChange>,
    /// 沒有跟著改的顯示行（要自己在歌詞表改）
    pub kept: Vec<(Id, LineKept)>,
    pub needs_review: bool,
    meta: Meta,
    next_id: Id,
}

/// 做不了的原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MetaRefusal {
    ReadOnly,
    Unchanged,
    Stale,
}

/// 新增標籤時用哪一族。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Family {
    Lrc,
    Spec,
}

fn clean(s: &Option<String>) -> Option<String> {
    s.as_ref()
        .map(|x| x.trim().to_string())
        .filter(|x| !x.is_empty())
}

/// 演唱者標籤目前的值裡用的分隔符（PV-48 的候選，長的先比）。
fn detect_join(value: &str) -> Option<&'static str> {
    const CANDIDATES: [&str; 10] = [
        " feat. ", " / ", " & ", "／", "、", "；", ";", "，", ",", "×",
    ];
    CANDIDATES.into_iter().find(|c| value.contains(c))
}

/// 一個欄位的標籤照新值改（ir-reference §4.2）。`keys`：（LRC 的鍵, 仕様書的鍵）；`ass_title`：標題另看 ASS 的 `Title`。
#[allow(clippy::too_many_arguments)]
fn sync(
    tags: &mut Vec<MetaTag>,
    keys: (Option<&str>, Option<&str>),
    ass_title: bool,
    value: &str,
    family: Family,
    removed: &mut Vec<(String, String)>,
    added: &mut Vec<(String, String)>,
) {
    let families: [(TagOrigin, Option<&str>); 3] = [
        (TagOrigin::Lrc, keys.0),
        (TagOrigin::Spec, keys.1),
        (TagOrigin::Ass, ass_title.then_some("Title")),
    ];
    let mut any = false;
    for (origin, key) in families {
        let Some(key) = key else { continue };
        let hits: Vec<usize> = tags
            .iter()
            .enumerate()
            .filter(|(_, t)| t.origin == origin && t.key.eq_ignore_ascii_case(key))
            .map(|(i, _)| i)
            .collect();
        let Some(&first) = hits.first() else { continue };
        any = true;
        tags[first].value = value.to_string();
        tags[first].raw = None;
        for &i in hits[1..].iter().rev() {
            let t = tags.remove(i);
            removed.push((t.key, t.value));
        }
    }
    if any || value.is_empty() {
        return;
    }
    let pick = match family {
        Family::Lrc => keys
            .0
            .map(|k| (k, TagOrigin::Lrc))
            .or(keys.1.map(|k| (k, TagOrigin::Spec))),
        Family::Spec => keys
            .1
            .map(|k| (k, TagOrigin::Spec))
            .or(keys.0.map(|k| (k, TagOrigin::Lrc))),
    };
    if let Some((key, origin)) = pick {
        // 放在檔頭、接在原有的檔頭標籤之後
        let at = tags
            .iter()
            .rposition(|t| t.after_line.is_none())
            .map_or(0, |i| i + 1);
        tags.insert(
            at,
            MetaTag {
                key: key.to_string(),
                value: value.to_string(),
                origin,
                raw: None,
                after_line: None,
            },
        );
        added.push((key.to_string(), value.to_string()));
    }
}

/// 顯示行改後的文字：這一行顯示的那一項有改才有；不必改時 None。
fn shown_text(text: &str, old: &Meta, new: &Meta) -> Result<Option<String>, LineKept> {
    let ws = crate::unicode::is_white_space;
    let end = text.trim_end_matches(ws).len();
    let found = credits_of(text);
    if found.len() > 1 {
        return Ok(None); // 一行寫了好幾組：不改（分不出要改哪一段）
    }
    if let Some((heads, value)) = found
        .first()
        .filter(|(_, v)| text[..end].ends_with(v.as_str()))
    {
        let start = end - value.len();
        // 每個標籤頭要顯示的值；這一行寫的和結構化欄位不同時，那一項不管它（照原樣）
        let mut want: Vec<Option<&str>> = Vec::new();
        for (head, role) in heads {
            let label = matches!(role, CreditRole::Source | CreditRole::Other)
                .then_some(head)
                .filter(|h| !h.is_empty());
            let same =
                |c: &&Credit| c.role == *role && (label.is_none() || c.label.as_ref() == label);
            let at = old
                .credits
                .iter()
                .filter(same)
                .position(|c| c.value == *value);
            want.push(match at {
                Some(i) => new
                    .credits
                    .iter()
                    .filter(same)
                    .nth(i)
                    .map(|c| c.value.as_str()),
                None => Some(value.as_str()),
            });
        }
        let first = want.first().copied().flatten();
        return if want.iter().any(|w| *w != first) {
            Err(LineKept::Differ)
        } else {
            match first {
                None => Err(LineKept::Removed),
                Some(v) if v == value.as_str() => Ok(None),
                Some(v) => Ok(Some(format!("{}{v}{}", &text[..start], &text[end..]))),
            }
        };
    }
    let start = text.len() - text.trim_start_matches(ws).len();
    if start >= end || old.title_display.as_deref() != Some(&text[start..end]) {
        return Ok(None);
    }
    match &new.title_display {
        None => Err(LineKept::Removed),
        Some(v) if *v == text[start..end] => Ok(None),
        Some(v) => Ok(Some(format!("{}{v}{}", &text[..start], &text[end..]))),
    }
}

impl Session {
    /// 曲目資訊對話框的起始內容。
    #[must_use]
    pub fn meta_spec(&self) -> MetaSpec {
        let m = &self.doc.meta;
        MetaSpec {
            title: m.title.clone(),
            title_display: m.title_display.clone(),
            artists: m.artists.clone(),
            album: m.album.clone(),
            credits: m.credits.clone(),
        }
    }

    /// 資訊區塊的顯示行（主軌標了資訊行的行的文字，照順序）：對話框旁邊對照用。
    #[must_use]
    pub fn info_lines(&self) -> Vec<String> {
        self.doc
            .main_track()
            .map(|t| {
                t.lines
                    .iter()
                    .filter(|l| l.marks.info)
                    .map(|l| l.words.iter().map(|w| w.text.as_str()).collect())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// 試算編輯曲目資訊，顯示行不動。`join`：演唱者接回標籤時偵測不到分隔符用的（`[metadata] artist_join_separator`）。
    pub fn meta_plan(&mut self, spec: &MetaSpec, join: &str) -> Result<MetaPlan, MetaRefusal> {
        self.meta_plan_with(spec, join, None)
    }

    /// 試算編輯曲目資訊。`lines`：一併更新顯示行（改字用的切分規則；None＝不動它們）。
    pub fn meta_plan_with(
        &mut self,
        spec: &MetaSpec,
        join: &str,
        lines: Option<&Rules>,
    ) -> Result<MetaPlan, MetaRefusal> {
        self.meta_pending = None;
        if self.read_only().is_some() {
            return Err(MetaRefusal::ReadOnly);
        }
        let old = self.doc.meta.clone();
        let mut meta = old.clone();
        let family = match self.doc.source.as_ref().map(|s| s.format.as_str()) {
            Some("spec") => Family::Spec,
            _ => Family::Lrc,
        };
        let (mut changes, mut removed, mut added) = (Vec::new(), Vec::new(), Vec::new());
        let show = |v: &Option<String>| v.clone().unwrap_or_default();
        // 標題
        let title = clean(&spec.title);
        if title != old.title {
            changes.push(("title", show(&old.title), show(&title)));
            sync(
                &mut meta.tags,
                (Some("ti"), Some("Title")),
                true,
                title.as_deref().unwrap_or(""),
                family,
                &mut removed,
                &mut added,
            );
            meta.title = title;
        }
        // 顯示標題：沒有對應的鍵，只改結構化欄位
        let display = clean(&spec.title_display);
        if display != old.title_display {
            changes.push(("title_display", show(&old.title_display), show(&display)));
            meta.title_display = display;
        }
        // 演唱者
        let artists: Vec<String> = spec
            .artists
            .iter()
            .map(|a| a.trim().to_string())
            .filter(|a| !a.is_empty())
            .collect();
        if artists != old.artists {
            let current = old
                .tags
                .iter()
                .find(|t| {
                    (t.origin == TagOrigin::Lrc && t.key.eq_ignore_ascii_case("ar"))
                        || (t.origin == TagOrigin::Spec && t.key.eq_ignore_ascii_case("Artist"))
                })
                .map(|t| t.value.clone())
                .unwrap_or_default();
            let sep = detect_join(&current).unwrap_or(join);
            let value = artists.join(sep);
            changes.push(("artists", old.artists.join(sep), value.clone()));
            sync(
                &mut meta.tags,
                (Some("ar"), Some("Artist")),
                false,
                &value,
                family,
                &mut removed,
                &mut added,
            );
            meta.artists = artists;
        }
        // 專輯
        let album = clean(&spec.album);
        if album != old.album {
            changes.push(("album", show(&old.album), show(&album)));
            sync(
                &mut meta.tags,
                (Some("al"), Some("Album")),
                false,
                album.as_deref().unwrap_or(""),
                family,
                &mut removed,
                &mut added,
            );
            meta.album = album;
        }
        // credits：作詞（第一個 lyrics）同步 `[lr:]`
        let credits: Vec<Credit> = spec
            .credits
            .iter()
            .filter(|c| !c.value.trim().is_empty())
            .map(|c| Credit {
                role: c.role,
                label: clean(&c.label),
                value: c.value.trim().to_string(),
            })
            .collect();
        if credits != old.credits {
            let lyr = |cs: &[Credit]| {
                cs.iter()
                    .find(|c| c.role == CreditRole::Lyrics)
                    .map(|c| c.value.clone())
            };
            let (before_lyr, after_lyr) = (lyr(&old.credits), lyr(&credits));
            changes.push((
                "credits",
                old.credits
                    .iter()
                    .map(|c| c.value.as_str())
                    .collect::<Vec<_>>()
                    .join("、"),
                credits
                    .iter()
                    .map(|c| c.value.as_str())
                    .collect::<Vec<_>>()
                    .join("、"),
            ));
            if before_lyr != after_lyr {
                sync(
                    &mut meta.tags,
                    (Some("lr"), None),
                    false,
                    after_lyr.as_deref().unwrap_or(""),
                    family,
                    &mut removed,
                    &mut added,
                );
            }
            meta.credits = credits;
        }
        if changes.is_empty() {
            return Err(MetaRefusal::Unchanged);
        }
        let mut next = self.doc.next_id.get();
        let mut alloc = move || {
            let id = Id::new(next).unwrap_or_else(|| unreachable!());
            next = next.saturating_add(1);
            id
        };
        let (mut shown, mut kept) = (Vec::new(), Vec::new());
        if let (Some(rules), Some(track)) = (lines, self.doc.main_track()) {
            for l in track.lines.iter().filter(|l| l.marks.info) {
                let now: String = l.words.iter().map(|w| w.text.as_str()).collect();
                match shown_text(&now, &old, &meta) {
                    Ok(None) => {}
                    Ok(Some(to)) => {
                        if let Ok(e) = text::edit_text(l, &to, rules, true, &[], &mut alloc) {
                            shown.push(SegChange {
                                track: track.id,
                                before: l.clone(),
                                after: e.line,
                                losses: e.losses,
                                attr_choices: e.attr_choices,
                                choices: e.choices,
                                readings_lost: e.readings_lost,
                                readings_changed: Vec::new(),
                            });
                        }
                    }
                    Err(why) => kept.push((l.id, why)),
                }
            }
        }
        let plan = MetaPlan {
            revision: self.revision,
            changes,
            needs_review: !(removed.is_empty() && shown.is_empty() && kept.is_empty()),
            removed,
            added,
            lines: shown,
            kept,
            meta,
            next_id: alloc(),
        };
        self.meta_pending = Some(plan.clone());
        Ok(plan)
    }

    /// 套用最近一次曲目資訊的試算；一個復原步驟。
    pub fn meta_commit(&mut self, revision: u64) -> Result<super::ChangeSet, MetaRefusal> {
        let plan = self.meta_pending.take().ok_or(MetaRefusal::Stale)?;
        if plan.revision != revision || self.revision != revision {
            return Err(MetaRefusal::Stale);
        }
        let before = self.doc.meta.clone();
        self.doc.meta = plan.meta.clone();
        let (from, mut sel) = (self.selection, self.selection);
        let mut edited = Vec::new();
        for c in &plan.lines {
            let Some((ti, li)) = self.locate(c.track, c.before.id) else {
                continue;
            };
            self.doc.tracks[ti].lines[li] = c.after.clone();
            edited.push((c.before.id, c.before.clone(), c.after.clone()));
            // 選到的單位可能不在了
            if sel.line == Some((c.track, c.before.id))
                && let Station::Unit(u) = sel.station
            {
                sel.station = match c.after.words.len() {
                    0 => Station::Head,
                    n => Station::Unit(u.min(n - 1)),
                };
                sel.anchor = None;
            }
        }
        let touched: Vec<Id> = edited.iter().map(|x| x.0).collect();
        let patches = match plan.lines.first() {
            Some(c) if !edited.is_empty() => vec![TrackPatch::changed(c.track, edited, None)],
            _ => Vec::new(),
        };
        if plan.next_id.get() > self.doc.next_id.get() && !touched.is_empty() {
            self.doc.next_id = plan.next_id;
        }
        self.history.push(Step {
            label: StepLabel {
                kind: "meta_edit",
                at: None,
                value: None,
                count: plan.changes.len(),
            },
            patches,
            meta: Some(Box::new((before, plan.meta))),
            singers: None,
            tracks: None,
            settings: None,
            stakes: None,
            source: None,
            before: from,
            after: sel,
        });
        self.selection = sel;
        self.revision += 1;
        self.rebuild_rows();
        Ok(self.change_set(touched, false))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::edit::open::{OpenRequest, open_lyrics};
    use crate::plugins::host::{Host, NoCalls};
    use crate::settings::Settings;

    fn session(text: &str) -> Session {
        session_with(text, &Settings::default())
    }

    fn session_with(text: &str, settings: &Settings) -> Session {
        let calls = NoCalls;
        let host = Host::new(std::iter::empty(), &calls);
        let opened = open_lyrics(
            &host,
            settings,
            &OpenRequest {
                bytes: text.as_bytes().to_vec(),
                ext: "lrc".into(),
                ..OpenRequest::default()
            },
        )
        .unwrap();
        Session::from_opened(opened, text.as_bytes().to_vec())
    }

    fn tags(s: &Session) -> Vec<(String, String)> {
        s.document()
            .meta
            .tags
            .iter()
            .map(|t| (t.key.clone(), t.value.clone()))
            .collect()
    }

    #[test]
    fn edits_sync_the_first_tag_of_each_family_and_drop_duplicates() {
        let mut s = session("[ti:Old]\n[ti:Dup]\n[ar:A／B]\n[00:01.00]あ\n");
        let mut spec = s.meta_spec();
        assert_eq!(spec.artists, ["A", "B"]);
        spec.title = Some("New".into());
        spec.artists = vec!["A".into(), "B".into(), "C".into()];
        let plan = s.meta_plan(&spec, "、").unwrap();
        // 重複的 [ti:] 刪掉 → 先給你看
        assert!(plan.needs_review);
        assert_eq!(plan.removed, [("ti".to_string(), "Dup".to_string())]);
        s.meta_commit(plan.revision).unwrap();
        // 演唱者照原本的分隔符接回去
        assert_eq!(
            tags(&s),
            [
                ("ti".to_string(), "New".to_string()),
                ("ar".to_string(), "A／B／C".to_string())
            ]
        );
        assert_eq!(s.document().meta.title.as_deref(), Some("New"));
        assert!(s.document().meta.tags[0].raw.is_none());
        // 一步復原
        s.undo().unwrap();
        assert_eq!(s.document().meta.title.as_deref(), Some("Old"));
        assert_eq!(tags(&s).len(), 3);
    }

    #[test]
    fn missing_tags_are_added_in_the_source_family_and_unchanged_is_refused() {
        let mut s = session("[ti:T]\n[00:01.00]あ\n");
        let mut spec = s.meta_spec();
        assert_eq!(
            s.meta_plan(&spec, "、").unwrap_err(),
            MetaRefusal::Unchanged
        );
        spec.album = Some("Al".into());
        spec.credits = vec![Credit {
            role: CreditRole::Lyrics,
            label: None,
            value: "L".into(),
        }];
        spec.title_display = Some("「T」".into());
        let plan = s.meta_plan(&spec, "、").unwrap();
        assert!(!plan.needs_review);
        s.meta_commit(plan.revision).unwrap();
        // 來源是 LRC：[al:]、[lr:] 加在檔頭標籤之後；顯示標題沒有鍵，只改結構化欄位
        assert_eq!(
            tags(&s),
            [
                ("ti".to_string(), "T".to_string()),
                ("al".to_string(), "Al".to_string()),
                ("lr".to_string(), "L".to_string())
            ]
        );
        assert_eq!(s.document().meta.title_display.as_deref(), Some("「T」"));
        // 清空：標籤留著、值變空（讀回來就沒有這個欄位）
        let mut spec = s.meta_spec();
        spec.album = None;
        let plan = s.meta_plan(&spec, "、").unwrap();
        s.meta_commit(plan.revision).unwrap();
        assert!(tags(&s).contains(&("al".to_string(), String::new())));
        assert!(s.document().meta.album.is_none());
    }

    /// 一併更新顯示行：只換它顯示的那個值，標籤與空白照原樣，時間跟著字；復原一次全部回來。
    #[test]
    fn display_lines_follow_when_asked() {
        // 名字都是編的
        const TEXT: &str = "[ti:T]\n[00:00.50]「<00:00.50>T<00:00.80>」\n\
            [00:01.00]<00:01.00>作<00:01.20>詞 ：<00:01.60>甲<00:01.80>乙<00:02.00>\n\
            [00:02.00]作曲・編曲：丙\n[00:03.00]訳：丁\n[00:05.00]あ\n";
        let rules = Rules::default();
        let mut settings = Settings::default();
        settings.conventions.recognize_info = true;
        let mut s = session_with(TEXT, &settings);
        assert_eq!(
            s.info_lines(),
            ["「T」", "作詞 ：甲乙", "作曲・編曲：丙", "訳：丁"]
        );
        let mut spec = s.meta_spec();
        spec.title_display = Some("『T2』".into());
        let set = |spec: &mut MetaSpec, role: CreditRole, v: &str| {
            spec.credits
                .iter_mut()
                .find(|c| c.role == role)
                .unwrap()
                .value = v.into();
        };
        set(&mut spec, CreditRole::Lyrics, "甲戊");
        set(&mut spec, CreditRole::Music, "己");
        spec.credits.retain(|c| c.role != CreditRole::Other);
        // 沒有勾：顯示行不動，也不必先看
        let plan = s.meta_plan(&spec, "、").unwrap();
        assert!(plan.lines.is_empty() && plan.kept.is_empty() && !plan.needs_review);
        let plan = s.meta_plan_with(&spec, "、", Some(&rules)).unwrap();
        assert!(plan.needs_review);
        let ids: Vec<Id> = s
            .doc
            .main_track()
            .unwrap()
            .lines
            .iter()
            .map(|l| l.id)
            .collect();
        // 作曲改了、編曲沒改，一行寫不下；譯者刪掉了：都不動、列出來
        assert_eq!(
            plan.kept,
            [(ids[2], LineKept::Differ), (ids[3], LineKept::Removed)]
        );
        let before = s.document().clone();
        s.meta_commit(plan.revision).unwrap();
        assert_eq!(
            s.info_lines(),
            ["『T2』", "作詞 ：甲戊", "作曲・編曲：丙", "訳：丁"]
        );
        // 沒換掉的字時間不動
        let l = &s.document().main_track().unwrap().lines[1];
        let at = |c: &str| {
            l.words
                .iter()
                .find(|w| w.text.contains(c))
                .and_then(|w| w.start)
                .map(crate::ir::Ms::get)
        };
        assert_eq!(
            (at("作"), at("詞"), at("甲")),
            (Some(1_000), Some(1_200), Some(1_600))
        );
        assert!(crate::validate::check_structure(s.document()).is_empty());
        s.undo().unwrap();
        assert_eq!(s.document().tracks, before.tracks);
        assert_eq!(s.document().meta, before.meta);
        // 兩項改成一樣：那一行跟著改
        let mut spec = s.meta_spec();
        set(&mut spec, CreditRole::Music, "庚");
        set(&mut spec, CreditRole::Arrange, "庚");
        let plan = s.meta_plan_with(&spec, "、", Some(&rules)).unwrap();
        assert_eq!((plan.lines.len(), plan.kept.len()), (1, 0));
        s.meta_commit(plan.revision).unwrap();
        assert_eq!(s.info_lines()[2], "作曲・編曲：庚");
    }

    #[test]
    fn spec_sources_add_spec_tags() {
        let mut s = session("@Title=T\n[00:01:00]あ\n");
        let mut spec = s.meta_spec();
        spec.album = Some("Al".into());
        // 仕様書沒有作詞的鍵 → 用 LRC 那一族的 [lr:]
        spec.credits = vec![Credit {
            role: CreditRole::Lyrics,
            label: None,
            value: "L".into(),
        }];
        let plan = s.meta_plan(&spec, "、").unwrap();
        assert_eq!(
            plan.added,
            [
                ("Album".to_string(), "Al".to_string()),
                ("lr".to_string(), "L".to_string())
            ]
        );
    }
}
