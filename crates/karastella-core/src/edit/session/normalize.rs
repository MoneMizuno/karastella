//! 曲目資訊的正規化（「工具 ▸ 批次整理曲目資訊…」；metadata-and-info-block §3）。
//!
//! - **標籤**：`[ti]`（與仕様書、ASS 的 `Title`）照大小寫策略改（照原樣、照顯示標題、小寫、字首大寫）；`[ar]`
//!   （與 `Artist`）照拆開用的分隔符拆開、照接起來用的分隔符接回。
//! - **資訊區塊的製作資訊行**（主軌上標了資訊行、符合「標籤頭＋分隔＋值」樣式的行；recognize/info）：冒號統一（全形
//!   `：`、半形 ` : ` 或照原樣）、標籤頭照語言 profile（ja：作詞、作曲、編曲、歌；出處與其他照原文）。改字走
//!   [`crate::edit::text::edit_text`]：保留的字之間照原本的切法，時間標籤一律不動；會丟時間的那一行不改、列出來。
//! - 其他歌詞行、時間一律不動。先試算（[`Session::normalize_plan`]）再套用（[`Session::normalize_commit`]），一個復原步驟。

use super::Session;
use crate::edit::history::{self, Step, StepLabel};
use crate::edit::text;
use crate::ir::{CreditRole, Id, LineKind, Meta, TagOrigin, TrackRole};
use crate::recognize::info::parse_credit;
use crate::segment::Rules;

/// 冒號（`[metadata] normalize_colon`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Colon {
    Fullwidth,
    Halfwidth,
    Keep,
}

/// `[ti]` 的大小寫（`[metadata] normalize_title_case`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitleCase {
    Keep,
    AsDisplay,
    Lower,
    Title,
}

#[derive(Clone, Debug)]
pub struct NormalizeOptions {
    pub colon: Colon,
    pub title_case: TitleCase,
    /// 標籤頭的語言 profile（`[metadata] credit_label_profile`）；None＝標籤頭照原文
    pub label_profile: Option<String>,
    /// 拆開演唱者用的分隔符（`[metadata] artist_separators`）；空的＝演唱者標籤不動
    pub artist_separators: Vec<String>,
    pub artist_join: String,
}

/// 改了的一項：（種類 `title`／`artist`／`info_line`, 行, 改前, 改後, 會丟的時間數）。`info_line` 會丟時間時不改。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalizeItem {
    pub what: &'static str,
    pub line: Option<Id>,
    pub before: String,
    pub after: String,
    pub lost_times: usize,
}

#[derive(Clone, Debug)]
pub struct NormalizePlan {
    pub revision: u64,
    pub items: Vec<NormalizeItem>,
    doc: crate::ir::Document,
}

/// 做不了的原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NormalizeRefusal {
    ReadOnly,
    Unchanged,
    Stale,
}

/// 字首大寫：每個英文單字的第一個字母大寫，其餘不動（已經大寫的不改小寫）；非英文字與符號照原樣。
#[must_use]
pub fn title_case(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_letter = false;
    for c in s.chars() {
        let letter = c.is_ascii_alphabetic() || (prev_letter && (c == '\'' || c == '’'));
        if c.is_ascii_alphabetic() && !prev_letter {
            out.push(c.to_ascii_uppercase());
        } else {
            out.push(c);
        }
        prev_letter = letter;
    }
    out
}

fn case_title(value: &str, mode: TitleCase, display: Option<&str>) -> String {
    match mode {
        TitleCase::Keep => value.to_string(),
        TitleCase::AsDisplay => display
            .filter(|d| !d.trim().is_empty())
            .unwrap_or(value)
            .to_string(),
        TitleCase::Lower => value.to_lowercase(),
        TitleCase::Title => title_case(value),
    }
}

/// 語言 profile 的標籤頭（ja；出處與其他照原文）。
fn profile_label(profile: &str, role: CreditRole) -> Option<&'static str> {
    match (profile, role) {
        ("ja", CreditRole::Lyrics) => Some("作詞"),
        ("ja", CreditRole::Music) => Some("作曲"),
        ("ja", CreditRole::Arrange) => Some("編曲"),
        ("ja", CreditRole::Vocal) => Some("歌"),
        _ => None,
    }
}

/// 製作資訊行的新文字；不用改時 None。
fn normalize_credit_line(text: &str, o: &NormalizeOptions) -> Option<String> {
    let (heads, value) = parse_credit(text)?;
    let lead_len = text.len() - text.trim_start().len();
    let trail_len = text.len() - text.trim_end().len();
    let (lead, body, trail) = (
        &text[..lead_len],
        &text[lead_len..text.len() - trail_len],
        &text[text.len() - trail_len..],
    );
    // 分隔＝第一個冒號（含前後的空白）；冒號之前是標籤頭（可以用 & 接好幾個）
    let colon_at = body.find([':', '：'])?;
    let colon_len = body[colon_at..].chars().next().map_or(1, char::len_utf8);
    let head_part = body[..colon_at].trim_end();
    let value_part = body[colon_at + colon_len..].trim_start();
    if value_part != value {
        return None;
    }
    let old_sep = &body[head_part.len()..body.len() - value_part.len()];
    let new_heads = match &o.label_profile {
        Some(p) => {
            // 照原文的接法（&）重組；只換認得的角色
            let mut parts: Vec<String> = Vec::new();
            let mut rest = head_part;
            for (h, role) in &heads {
                let at = rest.find(h.as_str()).unwrap_or(0);
                let pre = &rest[..at];
                parts.push(pre.to_string());
                parts.push(profile_label(p, *role).map_or_else(|| h.clone(), str::to_string));
                rest = &rest[at + h.len()..];
            }
            parts.push(rest.to_string());
            parts.concat()
        }
        None => head_part.to_string(),
    };
    let sep = match o.colon {
        Colon::Fullwidth => "：".to_string(),
        Colon::Halfwidth => " : ".to_string(),
        Colon::Keep => old_sep.to_string(),
    };
    let new = format!("{lead}{new_heads}{sep}{value_part}{trail}");
    (new != text).then_some(new)
}

fn join_artists(value: &str, o: &NormalizeOptions) -> String {
    if o.artist_separators.is_empty() || o.artist_join.is_empty() {
        return value.to_string();
    }
    let mut parts = vec![value.to_string()];
    for sep in &o.artist_separators {
        if sep.is_empty() {
            continue;
        }
        parts = parts
            .iter()
            .flat_map(|p| {
                p.split(sep.as_str())
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            })
            .collect();
    }
    let names: Vec<&str> = parts
        .iter()
        .map(|p| p.trim())
        .filter(|p| !p.is_empty())
        .collect();
    if names.len() < 2 {
        return value.to_string();
    }
    names.join(&o.artist_join)
}

fn is_title_tag(origin: TagOrigin, key: &str) -> bool {
    (origin == TagOrigin::Lrc && key.eq_ignore_ascii_case("ti"))
        || (matches!(origin, TagOrigin::Spec | TagOrigin::Ass) && key.eq_ignore_ascii_case("title"))
}

fn is_artist_tag(origin: TagOrigin, key: &str) -> bool {
    (origin == TagOrigin::Lrc && key.eq_ignore_ascii_case("ar"))
        || (origin == TagOrigin::Spec && key.eq_ignore_ascii_case("artist"))
}

impl Session {
    /// 試算正規化（不改文件）。沒有要改的時 `Unchanged`。
    pub fn normalize_plan(
        &mut self,
        o: &NormalizeOptions,
    ) -> Result<NormalizePlan, NormalizeRefusal> {
        if self.read_only().is_some() {
            return Err(NormalizeRefusal::ReadOnly);
        }
        let mut doc = self.doc.clone();
        let mut items = Vec::new();
        // 標籤
        let meta: &mut Meta = &mut doc.meta;
        let display = meta.title_display.clone();
        if let Some(t) = &meta.title {
            let new = case_title(t, o.title_case, display.as_deref());
            if &new != t {
                items.push(NormalizeItem {
                    what: "title",
                    line: None,
                    before: t.clone(),
                    after: new.clone(),
                    lost_times: 0,
                });
                meta.title = Some(new);
            }
        }
        for tag in &mut meta.tags {
            if is_title_tag(tag.origin, &tag.key) {
                let new = case_title(&tag.value, o.title_case, display.as_deref());
                if new != tag.value {
                    if !items.iter().any(|i| i.what == "title") {
                        items.push(NormalizeItem {
                            what: "title",
                            line: None,
                            before: tag.value.clone(),
                            after: new.clone(),
                            lost_times: 0,
                        });
                    }
                    tag.value = new;
                    tag.raw = None;
                }
            } else if is_artist_tag(tag.origin, &tag.key) {
                let new = join_artists(&tag.value, o);
                if new != tag.value {
                    items.push(NormalizeItem {
                        what: "artist",
                        line: None,
                        before: tag.value.clone(),
                        after: new.clone(),
                        lost_times: 0,
                    });
                    tag.value = new;
                    tag.raw = None;
                }
            }
        }
        // 資訊區塊的製作資訊行
        let mut next = doc.next_id.get();
        let mut alloc = || {
            let id = Id::new(next).unwrap_or_else(|| unreachable!());
            next = next.saturating_add(1);
            id
        };
        let rules = Rules::default();
        if let Some(ti) = doc.tracks.iter().position(|t| t.role == TrackRole::Main) {
            for li in 0..doc.tracks[ti].lines.len() {
                let line = &doc.tracks[ti].lines[li];
                if !line.marks.info || line.kind != LineKind::Lyric {
                    continue;
                }
                let old: String = line.words.iter().map(|w| w.text.as_str()).collect();
                let Some(new) = normalize_credit_line(&old, o) else {
                    continue;
                };
                // 整行一個單位（沒有讀音）的資訊行：改字後仍是一個單位，不照切分規則重切
                // （沒有時間的單位分界寫不進 LRC，重切會平白多一類 loss.unit_boundary）
                let whole = line.words.len() == 1 && line.words[0].readings.is_empty();
                let Ok(e) = text::edit_text(line, &new, &rules, !whole, &[], &mut alloc) else {
                    continue;
                };
                let lost = e.losses.len() + e.readings_lost.len();
                items.push(NormalizeItem {
                    what: "info_line",
                    line: Some(line.id),
                    before: old,
                    after: new,
                    lost_times: lost,
                });
                // 會丟時間（或讀音）的那一行不改：既有的時間標籤一律不動
                if lost == 0 {
                    doc.tracks[ti].lines[li] = e.line;
                }
            }
        }
        doc.next_id = Id::new(next).unwrap_or(doc.next_id);
        if items.iter().all(|i| i.lost_times > 0) {
            return Err(NormalizeRefusal::Unchanged);
        }
        Ok(NormalizePlan {
            revision: self.revision,
            items,
            doc,
        })
    }

    /// 套用試算的結果；一個復原步驟。
    pub fn normalize_commit(
        &mut self,
        plan: NormalizePlan,
    ) -> Result<super::ChangeSet, NormalizeRefusal> {
        if plan.revision != self.revision {
            return Err(NormalizeRefusal::Stale);
        }
        let patches = history::diff(&self.doc, &plan.doc);
        let lines: Vec<Id> = patches
            .iter()
            .flat_map(|p| p.lines.iter().map(|x| x.0))
            .collect();
        let meta = (self.doc.meta != plan.doc.meta)
            .then(|| Box::new((self.doc.meta.clone(), plan.doc.meta.clone())));
        let count = plan.items.iter().filter(|i| i.lost_times == 0).count();
        self.doc = plan.doc;
        let sel = self.selection;
        self.history.push(Step {
            label: StepLabel {
                kind: "meta_normalize",
                at: None,
                value: None,
                count,
            },
            patches,
            meta,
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

    fn opts() -> NormalizeOptions {
        NormalizeOptions {
            colon: Colon::Fullwidth,
            title_case: TitleCase::Title,
            label_profile: Some("ja".into()),
            artist_separators: vec!["/".into(), "&".into()],
            artist_join: "、".into(),
        }
    }

    #[test]
    fn title_case_capitalizes_word_starts_only() {
        assert_eq!(title_case("hello world"), "Hello World");
        assert_eq!(title_case("don't forget me NOW"), "Don't Forget Me NOW");
        assert_eq!(title_case("a+b (tv size)"), "A+B (Tv Size)");
        assert_eq!(title_case("朝に走る"), "朝に走る");
    }

    #[test]
    fn credit_lines_get_colon_and_label_but_times_stay() {
        let o = opts();
        assert_eq!(
            normalize_credit_line("作詞者 : 山田", &o).as_deref(),
            Some("作詞：山田")
        );
        assert_eq!(
            normalize_credit_line("Lyrics: Ann", &o).as_deref(),
            Some("作詞：Ann")
        );
        assert_eq!(normalize_credit_line("作詞：山田", &o), None);
        assert_eq!(normalize_credit_line("ふつうの歌詞", &o), None);
        let keep = NormalizeOptions {
            colon: Colon::Keep,
            label_profile: None,
            ..opts()
        };
        assert_eq!(normalize_credit_line("作詞 : 山田", &keep), None);
        let half = NormalizeOptions {
            colon: Colon::Halfwidth,
            ..opts()
        };
        assert_eq!(
            normalize_credit_line("作曲：B", &half).as_deref(),
            Some("作曲 : B")
        );
    }

    #[test]
    fn a_whole_line_credit_stays_one_unit() {
        let mut s = session(
            "[ti:t]
[00:00.50]作詞:山田
[00:01.00]<00:01.00>あ<00:02.00>
",
        );
        let plan = s.normalize_plan(&opts()).unwrap();
        s.normalize_commit(plan).unwrap();
        let l = &s.document().main_track().unwrap().lines[0];
        assert_eq!(l.words.len(), 1);
        assert_eq!(l.words[0].text, "作詞：山田");
        assert_eq!(l.start.map(crate::ir::Ms::get), Some(500));
    }

    #[test]
    fn plan_and_commit_touch_tags_and_info_lines_only() {
        let text = "[ti:hello world]\n[ar:A / B]\n[00:01.00]作詞者 : 山田\n[00:02.00]<00:02.00>あ<00:02.50>い<00:03.00>\n";
        let mut s = session(text);
        // 資訊行的標記（開檔時的辨識）
        let main = s
            .doc
            .tracks
            .iter()
            .position(|t| t.role == TrackRole::Main)
            .unwrap();
        let has_info = s.doc.tracks[main].lines.iter().any(|l| l.marks.info);
        assert!(has_info, "開檔時應辨識出資訊行");
        let before_lyric = s.doc.tracks[main].lines.last().unwrap().clone();
        let plan = s.normalize_plan(&opts()).unwrap();
        let whats: Vec<&str> = plan.items.iter().map(|i| i.what).collect();
        assert_eq!(whats, ["title", "artist", "info_line"]);
        s.normalize_commit(plan).unwrap();
        let tags: Vec<(String, String)> = s
            .doc
            .meta
            .tags
            .iter()
            .map(|t| (t.key.clone(), t.value.clone()))
            .collect();
        assert!(tags.contains(&("ti".into(), "Hello World".into())));
        assert!(tags.contains(&("ar".into(), "A、B".into())));
        let info = s.doc.tracks[main]
            .lines
            .iter()
            .find(|l| l.marks.info)
            .unwrap();
        let t: String = info.words.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(t, "作詞：山田");
        assert_eq!(
            info.start,
            s.doc.tracks[main]
                .lines
                .iter()
                .find(|l| l.marks.info)
                .unwrap()
                .start
        );
        // 歌詞行與時間不動
        assert_eq!(s.doc.tracks[main].lines.last().unwrap(), &before_lyric);
        // 一個復原步驟
        assert_eq!(s.history.undo_label().unwrap().kind, "meta_normalize");
        s.undo().unwrap();
        let t: String = s.doc.tracks[main]
            .lines
            .iter()
            .find(|l| l.marks.info)
            .unwrap()
            .words
            .iter()
            .map(|w| w.text.as_str())
            .collect();
        assert_eq!(t, "作詞者 : 山田");
        // 沒有要改的
        let mut clean = session("[ti:Hello]\n[00:01.00]あ\n");
        assert!(matches!(
            clean.normalize_plan(&opts()),
            Err(NormalizeRefusal::Unchanged)
        ));
    }
}
