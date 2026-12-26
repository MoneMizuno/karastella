//! 讀回來的辨識（模擬讀回，formats/README §8.4）：寫好之後照同一種格式讀回來、跑一次自動分軌，
//! 找出雙行的假名行、行內的翻譯與羅馬字回不去的地方。LRC 系列與 ASS 共用。
//!
//! 每一個寫出的實體行帶著位置鍵（軌、行、單位、子位置；子位置 1＝假名行），讀回來的行照原檔行號對回
//! （字幕格式是事件開始的行號）。規則判斷得出的會失去的資訊照分冊 §7 列；這裡只補規則判斷不了的
//! （同一類、同一個位置只算一次）。

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::diag::{Diagnostic, Severity};
use crate::encoding::Method;
use crate::formats::FormatId;
use crate::formats::lrc_write::time_only;
use crate::formats::read::{ReadOptions, ReadOutput};
use crate::formats::write::{Losses, PosKey};
use crate::ir::{Document, Id, Line, LineKind, Ms, ReadingTiming, TrackRole};
use crate::recognize::{self, Item};

/// 寫出的檔的排法：每個實體行一個位置鍵（LRC 系列），或每個 cue／事件（時間行的行號〔從 1 起〕、
/// 它文字的每一行的位置鍵）。
pub(crate) enum Layout {
    Lines(Vec<PosKey>),
    Cues(Vec<(u32, Vec<PosKey>)>),
}

/// cue 文字各行的位置鍵：前面的行屬於 L（`main`），最後 `extra.len()` 行依序是同一個 cue 裡的假名行、
/// 羅馬字行、翻譯行。
pub(crate) fn cue_rows(rows: usize, main: PosKey, extra: &[PosKey]) -> Vec<PosKey> {
    let own = rows.saturating_sub(extra.len()).max(1);
    let mut v = vec![main; own];
    v.extend(extra.iter().copied());
    v
}

/// 模擬讀回要用的東西。
pub(crate) struct Sim<'a> {
    pub doc: &'a Document,
    pub losses: &'a mut Losses,
    pub notices: &'a mut Vec<Diagnostic>,
}

/// 對不齊的整行假名：（文字, 段的（位置, 開始）, 行尾）。
type Unaligned = (String, Vec<(usize, u32)>, Option<u32>);

/// 讀回來的去處：（軌的角色, 軌的位置, 行）。
type Landing = (TrackRole, usize, Id);

/// 一行的讀音，換成行內的位置與寫出的座標（比對用）。
#[derive(Debug, Default, PartialEq, Eq)]
struct View {
    /// 不是只存時間的讀音：（開始位置, 結束位置, 文字）。
    spans: BTreeSet<(usize, usize, String)>,
    /// 有開始的讀音段：（讀音在行內的起點, 讀音文字裡的位置, 開始）；只存時間的讀音文字就是原文，
    /// 照行內位置記成（行內位置, 0, 開始）。和那個單位的開始同值、落在單位第一個字的不算（效果相同）。
    points: BTreeSet<(usize, usize, u32)>,
    /// independent 的行：假名行的行尾（reading_end；沒有時是行尾）。shared 的行尾就是主行的行尾，不比。
    end: Option<u32>,
    /// 對不齊的整行假名：（文字, 段的（位置, 開始）, 行尾）。
    unaligned: Option<Unaligned>,
}

fn view(l: &Line, conv: &dyn Fn(Ms) -> u32) -> View {
    let mut v = View::default();
    let mut unit_starts: BTreeMap<usize, Option<u32>> = BTreeMap::new();
    let mut off = 0usize;
    for (wi, w) in l.words.iter().enumerate() {
        let eff = w.start.or(if wi == 0 { l.start } else { None });
        unit_starts.insert(off, eff.map(conv));
        off += w.text.chars().count();
    }
    let independent = l.reading_timing == ReadingTiming::Independent;
    let mut off = 0usize;
    for (wi, w) in l.words.iter().enumerate() {
        let len = w.text.chars().count();
        for r in &w.readings {
            let span = usize::try_from(r.span.max(1)).unwrap_or(1);
            let from = r.base.map_or(0, |b| b.from as usize);
            let start = off + from;
            let end = if span == 1 {
                off + r.base.map_or(len, |b| b.to as usize)
            } else {
                let rest: usize = l.words[wi + 1..(wi + span).min(l.words.len())]
                    .iter()
                    .map(|x| x.text.chars().count())
                    .sum();
                let last_len = l
                    .words
                    .get(wi + span - 1)
                    .map_or(0, |x| x.text.chars().count());
                off + len + rest - last_len + r.base.map_or(last_len, |b| b.to as usize)
            };
            let only_time = time_only(l, wi, r);
            if !only_time {
                v.spans.insert((start, end, r.text.clone()));
            }
            let mut p = 0usize;
            for (k, s) in r.segments.iter().enumerate() {
                let t = s.start.map(conv).or_else(|| {
                    (k == 0 && from == 0 && !independent)
                        .then(|| unit_starts.get(&off).copied().flatten())
                        .flatten()
                });
                let at_unit = p == 0 && unit_starts.get(&start).copied().flatten() == t;
                if let Some(t) = t
                    && !at_unit
                {
                    v.points.insert(if only_time {
                        (start + p, 0, t)
                    } else {
                        (start, p, t)
                    });
                }
                p += s.text.chars().count();
            }
        }
        off += len;
    }
    v.end = if independent {
        l.reading_end.or(l.end).map(conv)
    } else {
        None
    };
    if let Some(lr) = &l.reading_unaligned {
        let mut p = 0usize;
        let mut segs = Vec::new();
        for s in &lr.segments {
            if let Some(t) = s.start {
                segs.push((p, conv(t)));
            }
            p += s.text.chars().count();
        }
        v.unaligned = Some((lr.text.clone(), segs, l.reading_end.map(conv)));
    }
    v
}

/// 位置在第幾個單位。
fn word_at(l: &Line, pos: usize) -> usize {
    let mut off = 0usize;
    for (wi, w) in l.words.iter().enumerate() {
        off += w.text.chars().count();
        if pos < off {
            return wi;
        }
    }
    l.words.len().saturating_sub(1)
}

impl Sim<'_> {
    /// 只加一次：同一類、同一個位置已經列過就不再列（README §8.4 的分工）；規則已經在整行列過的，
    /// 這一行的單位也不再列。
    fn add_once(&mut self, code: &'static str, key: PosKey, at: crate::diag::Location) {
        if !self.losses.has(code, key) && !self.losses.has(code, (key.0, key.1, 0, 0)) {
            self.losses.add(code, key, at);
        }
    }

    /// 內建格式的模擬讀回：照同一種格式讀回來。`layout` 是寫出的每一行的位置鍵（照輸出的順序）；
    /// `conv` 把 IR 的時間換成這次寫出的座標（加上偏移、捨入）。
    pub(crate) fn readback(
        &mut self,
        format: FormatId,
        encoding: &'static encoding_rs::Encoding,
        bytes: &[u8],
        layout: &Layout,
        conv: &dyn Fn(Ms) -> u32,
    ) {
        self.readback_with(layout, conv, format == FormatId::Ass, || {
            let opts = ReadOptions {
                encoding: Some((encoding, Method::Specified)),
                ..ReadOptions::default()
            };
            match crate::formats::read_as(format, bytes, &opts) {
                Some(Ok(r)) => Ok(r),
                _ => Err("limit"),
            }
        });
    }

    /// 模擬讀回。`read` 讀回寫出的檔（讀回來的行的 `origins.order` 是原檔行號）；只在要比對時才呼叫。
    /// 讀不回來時回 `export.readback_unchecked` 的 `stage`。`layers`：辨識也開效果疊層（寫成 ASS 時）。
    #[allow(clippy::too_many_lines)]
    pub(crate) fn readback_with(
        &mut self,
        layout: &Layout,
        conv: &dyn Fn(Ms) -> u32,
        layers: bool,
        read: impl FnOnce() -> Result<ReadOutput, &'static str>,
    ) {
        let keys: Vec<PosKey> = match layout {
            Layout::Lines(k) => k.clone(),
            Layout::Cues(c) => c.iter().flat_map(|x| x.1.iter().copied()).collect(),
        };
        let keys = keys.as_slice();
        let doc = self.doc;
        let tracks = &doc.tracks;
        let role = |k: &PosKey| {
            k.0.checked_sub(1)
                .and_then(|t| tracks.get(t))
                .map(|t| t.role)
        };
        // 檔頭標籤的鍵是 (0, 0, 0, 序號)：軌的位置是 0
        let is_kana = |k: &PosKey| k.0 > 0 && k.3 == 1;
        let kana = keys.iter().any(is_kana);
        let inline = keys.iter().any(|k| {
            k.3 == 0
                && matches!(
                    role(k),
                    Some(TrackRole::Translation | TrackRole::Romanization)
                )
        });
        let main_keys: Vec<&PosKey> = keys
            .iter()
            .filter(|k| k.3 == 0 && role(k) == Some(TrackRole::Main))
            .collect();
        // 開始相同的兩行以上（沒有雙行、行內時只給「會被分走」的提示）
        let same_start = {
            let mut seen: BTreeSet<Ms> = BTreeSet::new();
            let main = doc.main_track().map_or(&[][..], |t| t.lines.as_slice());
            main.iter()
                .filter(|l| l.kind == LineKind::Lyric)
                .filter_map(|l| l.start.or_else(|| l.words.iter().find_map(|w| w.start)))
                .any(|h| !seen.insert(h))
        };
        if !kana && !inline && !same_start {
            return;
        }
        let mut back = match read() {
            Ok(b) => b,
            Err(stage) => {
                self.notices.push(
                    Diagnostic::new(
                        Severity::Info,
                        "export.readback_unchecked",
                        "the split after reading back was not checked",
                    )
                    .arg("stage", stage),
                );
                return;
            }
        };
        // 固定的設定：自動分軌；寫成 ASS 時效果疊層也開（README §8.4）
        let rec = recognize::Options {
            split: true,
            layers,
            ..recognize::Options::default()
        };
        let outcome = recognize::run(&mut back.document, &back.origins, &rec);
        if outcome.items.contains(&Item::Incomplete) {
            self.notices.push(
                Diagnostic::new(
                    Severity::Info,
                    "export.readback_unchecked",
                    "the split after reading back was not checked",
                )
                .arg("stage", "incomplete"),
            );
            return;
        }
        let bd: &Document = &back.document;
        // 讀回來的行 → 實體行（原檔行號）
        let phys_id: BTreeMap<u32, Id> = back
            .origins
            .order
            .iter()
            .filter(|(_, o)| o.1 == 0)
            .map(|(id, o)| (o.0, *id))
            .collect();
        // 每一個位置鍵 → 讀回來的行：cue 的第一行是 cue 那一行，其他行照拆出來的行（`CueLine` 的 row）
        let split_rows: BTreeMap<(Id, u32), Id> = outcome
            .items
            .iter()
            .filter_map(|it| match it {
                Item::CueLine { cue, line, row } => Some(((*cue, *row), *line)),
                _ => None,
            })
            .collect();
        let slots: Vec<Option<Id>> = match layout {
            Layout::Lines(k) => (0..k.len())
                .map(|i| {
                    u32::try_from(i + 1)
                        .ok()
                        .and_then(|p| phys_id.get(&p).copied())
                })
                .collect(),
            Layout::Cues(c) => {
                let mut v = Vec::new();
                for (line_no, rows) in c {
                    let cue = phys_id.get(line_no).copied();
                    for r in 0..rows.len() {
                        v.push(cue.and_then(|id| {
                            if r == 0 {
                                Some(id)
                            } else {
                                u32::try_from(r)
                                    .ok()
                                    .and_then(|r| split_rows.get(&(id, r)).copied())
                            }
                        }));
                    }
                }
                v
            }
        };
        let id_at = |i: usize| slots.get(i).copied().flatten();
        let phys_of: BTreeMap<Id, usize> = keys
            .iter()
            .enumerate()
            .filter_map(|(i, _)| id_at(i).map(|id| (id, i)))
            .collect();
        let absorbed: BTreeMap<Id, Id> = outcome
            .items
            .iter()
            .filter_map(|it| match it {
                Item::Reading { line, host, .. } | Item::Unaligned { line, host } => {
                    Some((*line, *host))
                }
                _ => None,
            })
            .collect();
        // 讀回來的行、位置鍵各在哪裡：每一行都要查，不從頭找（重複時取第一個）
        let mut by_id: HashMap<Id, (TrackRole, usize, &Line)> = HashMap::new();
        for (ti, t) in bd.tracks.iter().enumerate() {
            for l in &t.lines {
                by_id.entry(l.id).or_insert((t.role, ti, l));
            }
        }
        let back_line = |id: Id| by_id.get(&id).copied();
        let mut key_at: HashMap<PosKey, usize> = HashMap::new();
        for (i, k) in keys.iter().enumerate() {
            key_at.entry(*k).or_insert(i);
        }
        let ident = |m: Ms| m.get();
        // ── 假名行
        for (i, k) in keys.iter().enumerate() {
            if !is_kana(k) {
                continue;
            }
            let (ti, li) = (k.0 - 1, k.1 - 1);
            let Some(l) = doc.tracks.get(ti).and_then(|t| t.lines.get(li)) else {
                continue;
            };
            let host_key = (k.0, k.1, 0, 0);
            let at = crate::diag::Location {
                track: Some(doc.tracks[ti].id),
                line: Some(l.id),
                ..crate::diag::Location::default()
            };
            let kana_id = id_at(i);
            let host_phys = key_at.get(&host_key).copied();
            let merged = kana_id
                .and_then(|id| absorbed.get(&id))
                .filter(|h| phys_of.get(h).copied() == host_phys)
                .and_then(|h| back_line(*h));
            // 沒有併回的假名行另列 `loss.track`；讀音照讀回來的主行比（例：兩者時ルビ照樣保住）
            let host_back = host_phys.and_then(id_at).and_then(back_line);
            let b = match (merged, host_back) {
                (Some((_, _, b)), _) => Some(b),
                (None, hb) => {
                    self.add_once("loss.track", host_key, at.clone());
                    hb.map(|x| x.2)
                }
            };
            let Some(b) = b else {
                for (wi, w) in l.words.iter().enumerate() {
                    for r in &w.readings {
                        let wk = (k.0, k.1, wi + 1, 0);
                        let wat = crate::diag::Location {
                            word: Some(w.id),
                            ..at.clone()
                        };
                        if !time_only(l, wi, r) {
                            self.add_once("loss.reading", wk, wat.clone());
                        }
                        if r.segments.iter().any(|s| s.start.is_some()) {
                            self.add_once("loss.reading_time", wk, wat);
                        }
                    }
                }
                if l.reading_unaligned.is_some() {
                    self.add_once("loss.reading_unaligned", host_key, at);
                }
                continue;
            };
            let mine = view(l, conv);
            let got = view(b, &ident);
            let word_at_pos = |pos: usize| {
                let wi = word_at(l, pos);
                (
                    (k.0, k.1, wi + 1, 0),
                    crate::diag::Location {
                        word: l.words.get(wi).map(|w| w.id),
                        ..at.clone()
                    },
                )
            };
            for s in mine.spans.difference(&got.spans) {
                let merged_into = got
                    .spans
                    .iter()
                    .any(|g| g.0 <= s.0 && s.1 <= g.1 && (g.0, g.1) != (s.0, s.1));
                let (wk, wat) = word_at_pos(s.0);
                self.add_once(
                    if merged_into {
                        "loss.reading_span"
                    } else {
                        "loss.reading"
                    },
                    wk,
                    wat,
                );
            }
            for p in mine.points.difference(&got.points) {
                let (wk, wat) = word_at_pos(p.0);
                self.add_once("loss.reading_time", wk, wat);
            }
            let independent = l.reading_timing == ReadingTiming::Independent;
            let got_end = if b.reading_timing == ReadingTiming::Independent {
                got.end
            } else {
                b.end.map(ident)
            };
            if independent && mine.end != got_end && mine.unaligned.is_none() {
                self.add_once("loss.reading_time", host_key, at.clone());
            }
            if mine.unaligned != got.unaligned {
                self.add_once("loss.reading_unaligned", host_key, at);
            }
        }
        // ── 行內的翻譯與羅馬字：原本的每一條軌一對一對到讀回來的軌
        let mut landed: BTreeMap<usize, Vec<(usize, Option<Landing>)>> = BTreeMap::new();
        for (i, k) in keys.iter().enumerate() {
            if k.3 != 0
                || !matches!(
                    role(k),
                    Some(TrackRole::Translation | TrackRole::Romanization)
                )
            {
                continue;
            }
            let got = id_at(i).and_then(back_line).map(|(r, bt, b)| (r, bt, b.id));
            landed.entry(k.0 - 1).or_default().push((i, got));
        }
        let mut pairs: Vec<(usize, usize, usize)> = Vec::new(); // （收到的行數, 原軌, 讀回軌）
        for (&ot, v) in &landed {
            let mut by: BTreeMap<usize, usize> = BTreeMap::new();
            for (_, g) in v {
                if let Some((r, bt, _)) = g
                    && matches!(r, TrackRole::Translation | TrackRole::Romanization)
                {
                    *by.entry(*bt).or_insert(0) += 1;
                }
            }
            for (bt, n) in by {
                pairs.push((n, ot, bt));
            }
        }
        pairs.sort_by_key(|x| (std::cmp::Reverse(x.0), x.1, x.2));
        let mut matched: BTreeMap<usize, usize> = BTreeMap::new();
        let mut used: BTreeSet<usize> = BTreeSet::new();
        for (_, ot, bt) in pairs {
            if !matched.contains_key(&ot) && !used.contains(&bt) {
                matched.insert(ot, bt);
                used.insert(bt);
            }
        }
        for (ot, v) in landed {
            let orole = doc.tracks[ot].role;
            for (i, got) in v {
                let k = keys[i];
                let x = &doc.tracks[ot].lines[k.1 - 1];
                let ok = got.is_some_and(|(r, bt, bid)| {
                    r == orole
                        && matched.get(&ot) == Some(&bt)
                        && back_line(bid)
                            .and_then(|(_, _, b)| b.pair)
                            .and_then(|p| phys_of.get(&p).copied())
                            .and_then(|pp| keys.get(pp))
                            .and_then(|pk| doc.tracks.get(pk.0 - 1)?.lines.get(pk.1 - 1))
                            .map(|m| m.id)
                            == x.pair
                });
                if !ok {
                    let at = crate::diag::Location {
                        track: Some(doc.tracks[ot].id),
                        line: Some(x.id),
                        ..crate::diag::Location::default()
                    };
                    self.add_once("loss.track", k, at);
                }
            }
        }
        // ── 寫出前在主軌的行，讀回來被分走：不算失去，另外提示
        let main_role = TrackRole::Main;
        let split = main_keys
            .iter()
            .filter(|k| {
                let Some(id) = key_at.get(**k).copied().and_then(id_at) else {
                    return false;
                };
                absorbed.contains_key(&id) || back_line(id).is_some_and(|(r, _, _)| r != main_role)
            })
            .count();
        if split > 0 {
            self.notices.push(
                Diagnostic::new(
                    Severity::Info,
                    "export.readback_split",
                    "some main-track lines will be split off by auto-split when read back",
                )
                .arg("count", i64::try_from(split).unwrap_or(i64::MAX)),
            );
        }
    }
}
