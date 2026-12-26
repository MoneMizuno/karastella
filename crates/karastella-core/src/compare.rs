//! 語意相等（`docs/spec/ir-reference.md` §10；換格式的比對見 formats/README §6）。
//!
//! 回傳看得懂的差異清單（空的＝相等）。時間依輸出精度比（各自捨入到 `unit` 毫秒）。

use std::collections::BTreeSet;

use crate::diag::Location;
use crate::ir::{Document, Id, Line, LineKind, Ms, TagOrigin};

/// 比對的設定。
#[derive(Clone, Debug, Default)]
pub struct CompareOptions {
    /// 時間的比對精度（毫秒；0 或 1＝照原值）。
    pub unit: u32,
    /// 換格式的比對：檔頭標籤只比結構化欄位，不比 format_attrs（README §6）。
    pub cross_format: bool,
    /// 開了守護空格：比行尾空白。
    pub trailing_ws: bool,
    /// 不比的位置（會失去的資訊列出的位置所在的行，用 a 的識別碼）。
    pub skip: Vec<Location>,
    /// 寫成字幕格式（README §10.11）：清空畫面的空行、原樣行、列入會失去而沒寫的行不在讀回來的檔裡，
    /// 兩邊都先拿掉再一行一行比。
    pub drop_unwritten: bool,
    /// 偏移換算進了時間（寫成沒有偏移標籤的格式）：a 的時間先加上偏移再比。
    pub offset_applied: bool,
    /// 寫出時照開始時間排了序（WebVTT，§11 VTT-1）：a 的行先照有效開始穩定排序再比。
    pub sort_by_start: bool,
    /// 原樣行不寫（換格式而來源或目標不是 LRC 系列；README §10.3）：兩邊都先拿掉。
    pub drop_passthrough: bool,
    /// 主軌的這些行（a 的識別碼）寫出的假名行讀回來沒有併回讀音、留在主軌（列入 `loss.track`，
    /// README §8.4）：b 在它們後面多一行，不比。
    pub extra_after: Vec<Id>,
    /// 寫成樣式的聲部（ASS）讀回來不反推（formats/README §10.11）：不比聲部。
    pub unread_part: bool,
    /// 寫成粗體的強調讀回來不反推（formats/README §10.11）：不比強調。
    pub unread_emphasis: bool,
    /// 寫成 ASS 的ルビ只蓋住單位的一部分時，讀回來那個單位被切開（formats/ass §7.10，不算失去）：
    /// 照 a 的單位把 b 相鄰的單位併回去再比。
    pub rejoin_units: bool,
    /// 非主軌裡列了 `loss.track` 的行（a 的識別碼；README §8.4）：讀回來回不到原本的軌——成為主軌多出的行
    /// （LRC 系列的行內、字幕各自一個 cue、同時歌詞插成的行），或併進配對主行的 cue（字幕同一個 cue）。
    /// a 先拿掉這些行（拿掉後空了的軌也拿掉），b 的主軌照文字抵銷多出的行、拿掉併進來的文字再比。
    pub lost_lines: Vec<Id>,
    /// 列了 `loss.unpaired_line`、`loss.untimed` 的行（a 的識別碼）：沒有寫出，a 先拿掉（拿掉後空了的軌也拿掉）再比。
    pub unwritten: Vec<Id>,
    /// 曲目資訊列入了沒有位置的 `loss.meta`（沒有標籤的結構化欄位寫不出，ir-reference §4.2）：
    /// 換格式時結構化欄位不比，同有標籤位置的時候。
    pub meta_lost: bool,
}

fn round(v: Option<Ms>, unit: u32) -> Option<u32> {
    let v = v?.get();
    if unit <= 1 {
        return Some(v);
    }
    let r = (u64::from(v) + u64::from(unit / 2)) / u64::from(unit) * u64::from(unit);
    Some(u32::try_from(r).unwrap_or(u32::MAX))
}

/// 一個位置：（軌、行）的索引。
fn locate(doc: &Document, id: Id) -> Option<(usize, usize)> {
    doc.tracks
        .iter()
        .enumerate()
        .find_map(|(ti, t)| t.lines.iter().position(|l| l.id == id).map(|li| (ti, li)))
}

fn singers(doc: &Document, ids: &[Id]) -> Vec<String> {
    ids.iter()
        .map(|id| {
            doc.singers
                .iter()
                .find(|s| s.id == *id)
                .map_or(String::new(), |s| format!("{}/{:?}", s.name, s.kind))
        })
        .collect()
}

fn header_set(doc: &Document) -> BTreeSet<(String, String)> {
    doc.meta
        .tags
        .iter()
        .filter(|t| {
            let k = t.key.to_ascii_lowercase();
            let ruby = t.origin == TagOrigin::Spec
                && k.strip_prefix("ruby")
                    .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()));
            !ruby && k != "offset"
        })
        .map(|t| (t.key.to_ascii_lowercase(), t.value.clone()))
        .collect()
}

/// 要比的行（`drop_unwritten` 時拿掉沒寫出的）。
/// 寫成字幕格式時不寫的行：原樣行、沒有看得到的字的行、推不出開始的行（README §10.3）。
fn kept<'l>(
    lines: &'l [Line],
    opts: &CompareOptions,
    lost: Option<&dyn Fn(Id) -> bool>,
) -> Vec<(usize, &'l Line)> {
    lines
        .iter()
        .enumerate()
        .filter(|(_, l)| {
            let pass = l.kind == LineKind::Passthrough;
            // 列入會失去而沒寫的原樣行（例：寫成仕様書時的註解，lrc-family §12 L-2）
            let lost_pass = pass && lost.is_some_and(|f| f(l.id));
            !(opts.drop_passthrough && pass)
                && !lost_pass
                && (!opts.drop_unwritten
                    || (l.kind == LineKind::Lyric
                        && l.words.iter().any(|w| !w.text.trim().is_empty())
                        // 非主軌的行沒有自己的時間時借配對的主行（ir-reference §12.1 第 1 項）
                        && (l.start.is_some()
                            || l.words.iter().any(|w| w.start.is_some())
                            || l.pair.is_some())))
        })
        .collect()
}

/// 每一行在「要比的行」裡的位置（軌、第幾行）。
type KeptIndex = std::collections::HashMap<Id, (usize, usize)>;

/// 每一行在「要比的行」裡的位置：pair 比對象的位置用（拿掉不比的行之後再數）。
fn kept_index(
    doc: &Document,
    opts: &CompareOptions,
    lost: Option<&dyn Fn(Id) -> bool>,
) -> KeptIndex {
    let mut out = std::collections::HashMap::new();
    for (ti, t) in doc.tracks.iter().enumerate() {
        for (k, (_, l)) in kept(&t.lines, opts, lost).into_iter().enumerate() {
            out.insert(l.id, (ti, k));
        }
    }
    out
}

/// 寫成雙行時會寫出假名行：文件裡有讀音或對不齊的整行假名（往返時讀回來要跑自動分軌才比得了）。
pub fn writes_kana_lines(doc: &Document, dual: bool) -> bool {
    dual && doc
        .tracks
        .iter()
        .flat_map(|t| t.lines.iter())
        .any(|l| l.reading_unaligned.is_some() || l.words.iter().any(|w| !w.readings.is_empty()))
}

/// 寫出的假名行讀回來沒有併回讀音、列入 `loss.track` 的主軌行（README §8.4；`extra_after` 用）。
pub fn unmerged_kana(doc: &Document, losses: &[crate::formats::write::Loss]) -> Vec<Id> {
    let Some(main) = doc.main_track() else {
        return Vec::new();
    };
    losses
        .iter()
        .filter(|l| l.code == "loss.track")
        .flat_map(|l| l.positions.iter())
        .filter(|p| p.track == Some(main.id) && p.word.is_none())
        .filter_map(|p| p.line)
        .collect()
}

/// 非主軌裡列了 `loss.track` 的行（`lost_lines` 用）。
pub fn lost_track_lines(doc: &Document, losses: &[crate::formats::write::Loss]) -> Vec<Id> {
    let main = doc.main_track().map(|t| t.id);
    losses
        .iter()
        .filter(|l| l.code == "loss.track")
        .flat_map(|l| l.positions.iter())
        .filter(|p| p.track.is_some() && p.track != main && p.word.is_none())
        .filter_map(|p| p.line)
        .collect()
}

/// 拿掉行尾的字之後：讀音的範圍剛好是整個單位時，寫成「沒有寫範圍」（同一個意思）。
fn whole_bases(l: &mut Line) {
    let lens: Vec<u32> = l
        .words
        .iter()
        .map(|w| u32::try_from(w.text.chars().count()).unwrap_or(u32::MAX))
        .collect();
    for (i, w) in l.words.iter_mut().enumerate() {
        for r in &mut w.readings {
            let last = lens.get(i + usize::try_from(r.span.max(1)).unwrap_or(1) - 1);
            if r.base.is_some_and(|b| b.from == 0 && Some(&b.to) == last) {
                r.base = None;
            }
        }
    }
}

/// `lost_lines` 的正規化：a 拿掉那些行（空了的軌也拿掉）；b 裡那些行的三種去處都照文字抵銷——配對主行的文字
/// 結尾是「換行＋那些行」時拿掉、主軌多出的行、非主軌裡沒有配對的行（空了的軌也拿掉）。回傳正規化後的 (a, b)。
fn without_lost(a: &Document, b: &Document, lost: &[Id]) -> (Document, Document) {
    let text = |l: &Line| -> String { l.words.iter().map(|w| w.text.as_str()).collect() };
    let own = |l: &Line| l.start.or_else(|| l.words.iter().find_map(|w| w.start));
    let mut a2 = a.clone();
    // 被拿掉的行：（配對的主行, 文字, 寫出的開始——自己的，沒有時跟著配對的主行）
    let mut gone: Vec<(Option<Id>, String, Option<Ms>)> = Vec::new();
    let mut emptied: Vec<usize> = Vec::new();
    for (ti, t) in a2.tracks.iter_mut().enumerate() {
        if t.role == crate::ir::TrackRole::Main {
            continue;
        }
        let before = t.lines.len();
        t.lines.retain(|l| {
            let keep = !lost.contains(&l.id);
            if !keep {
                let at = own(l).or_else(|| {
                    let (ti, li) = locate(a, l.pair?)?;
                    own(&a.tracks[ti].lines[li])
                });
                gone.push((l.pair, text(l).trim().to_string(), at));
            }
            keep
        });
        if before > 0 && t.lines.is_empty() {
            emptied.push(ti);
        }
    }
    for ti in emptied.into_iter().rev() {
        a2.tracks.remove(ti);
    }
    let mut b2 = b.clone();
    let Some(mi) = b2
        .tracks
        .iter()
        .position(|t| t.role == crate::ir::TrackRole::Main)
    else {
        return (a2, b2);
    };
    // a 的主軌裡的歌詞行（文字, 開始）：b 的主軌裡認得出來的先抵掉，剩下的才是多出來的
    let mut a_main: Vec<(String, Option<Ms>)> = a2
        .main_track()
        .into_iter()
        .flat_map(|t| &t.lines)
        .filter(|l| l.kind != LineKind::Passthrough)
        .map(|l| (text(l).trim().to_string(), own(l)))
        .collect();
    // 時間差在一個 10 毫秒以內（寫出時捨入）算同一刻；有一邊沒有時間時不看時間
    let near = |x: Option<Ms>, y: Option<Ms>| match (x, y) {
        (Some(x), Some(y)) => x.get().abs_diff(y.get()) <= 10,
        _ => true,
    };
    // 併進配對主行的 cue：那一行（照 a 的識別碼找不到 b 的行，用文字）結尾是「換行＋文字」時拿掉。同一個 cue 後面可能接了
    // 好幾行（羅馬字、翻譯）：從最後一行往前拿，拿到沒有可以拿的為止
    let mut pending = gone;
    loop {
        let before = pending.len();
        pending.retain(|(pair, t, _)| {
            let host = pair.and_then(|p| {
                a2.main_track()
                    .and_then(|m| m.lines.iter().find(|l| l.id == p))
                    .map(|l| text(l).trim().to_string())
            });
            let Some(h) = host else { return true };
            for l in &mut b2.tracks[mi].lines {
                let full = text(l);
                let suffix = format!("\n{t}");
                let Some(rest) = full.trim_end().strip_suffix(&suffix) else {
                    continue;
                };
                if rest.trim() == h || rest.trim_start().starts_with(&format!("{h}\n")) {
                    // 從最後一個單位往前拿掉後綴；整個拿掉的單位的開始，是前一個單位的明寫結束
                    // （cue 裡接在後面的行從那個時間開始，webvtt §6.3、ass §7.4「同一個事件的排法」）
                    let mut cut = full.len() - full.trim_end().len() + suffix.len();
                    let mut popped_start = None;
                    while cut > 0 {
                        let Some(w) = l.words.last_mut() else { break };
                        if w.text.len() <= cut {
                            cut -= w.text.len();
                            popped_start = w.start.or(popped_start);
                            l.words.pop();
                        } else {
                            let keep = w.text.len() - cut;
                            w.text.truncate(keep);
                            cut = 0;
                        }
                    }
                    let head = l.start;
                    let only = l.words.len() == 1;
                    if let Some(st) = popped_start
                        && let Some(w) = l.words.last_mut()
                        && w.end.is_none()
                        && w.start
                            .or(if only { head } else { None })
                            .is_some_and(|ws| ws < st)
                    {
                        w.end = Some(st);
                    }
                    whole_bases(l);
                    return false;
                }
            }
            true
        });
        if pending.len() == before {
            break;
        }
    }
    let mut leftover: Vec<(String, Option<Ms>)> =
        pending.into_iter().map(|(_, t, at)| (t, at)).collect();
    // 主軌多出的行：不是 a 的主軌裡的（文字與時間都對得上的先抵掉），又是被拿掉的行之一時抵銷
    let mut out = Vec::new();
    for l in std::mem::take(&mut b2.tracks[mi].lines) {
        if l.kind == LineKind::Passthrough {
            out.push(l);
            continue;
        }
        let (t, at) = (text(&l).trim().to_string(), own(&l));
        let hit = |x: &(String, Option<Ms>)| x.0 == t && near(x.1, at);
        if let Some(k) = a_main.iter().position(hit) {
            a_main.remove(k);
        } else if let Some(k) = leftover
            .iter()
            .position(hit)
            .or_else(|| leftover.iter().position(|x| x.0 == t))
        {
            leftover.remove(k);
            continue;
        }
        out.push(l);
    }
    b2.tracks[mi].lines = out;
    // 分到了軌、但配對不見的行（例：主行的事件長度是 0、不參加分組，ass §6 第 6 點）：b 的非主軌照文字抵銷
    let mut emptied: Vec<usize> = Vec::new();
    for (ti, t) in b2.tracks.iter_mut().enumerate() {
        if t.role == crate::ir::TrackRole::Main || leftover.is_empty() {
            continue;
        }
        let before = t.lines.len();
        t.lines.retain(|l| {
            let x = text(l).trim().to_string();
            match leftover.iter().position(|y| y.0 == x) {
                Some(k) if l.pair.is_none() => {
                    leftover.remove(k);
                    false
                }
                _ => true,
            }
        });
        if before > 0 && t.lines.is_empty() {
            emptied.push(ti);
        }
    }
    for ti in emptied.into_iter().rev() {
        b2.tracks.remove(ti);
    }
    (a2, b2)
}

/// 往返（formats/README §6）的結果。
#[derive(Debug)]
pub struct Roundtrip {
    /// 寫出的結果（losses 的位置不比）。
    pub written: crate::formats::write::WriteOutput,
    /// 讀回來的文件。
    pub back: Document,
    /// 差異（空的＝相等）。
    pub diffs: Vec<String>,
}

/// 往返失敗：寫不出或讀不回來。
#[derive(Debug)]
pub enum RoundtripError {
    /// 這個格式還沒有 reader 或 writer。
    NotImplemented,
    Write(crate::formats::write::WriteError),
    Read(crate::formats::read::ReadError),
}

/// 往返的寫出：照寫檔選項寫出（一律不走原檔位元組捷徑）；`None`＝這個格式還沒有 writer。
pub type WriteFn<'a> = dyn Fn(
        &crate::formats::write::WriteOptions,
    ) -> Option<Result<crate::formats::write::WriteOutput, crate::formats::write::WriteError>>
    + 'a;

/// 往返的讀回：用寫出的編碼讀回來；`None`＝這個格式還沒有 reader。
pub type ReadFn<'a> = dyn Fn(
        &[u8],
        &crate::formats::read::ReadOptions,
    ) -> Option<Result<crate::formats::read::ReadOutput, crate::formats::read::ReadError>>
    + 'a;

/// 往返要用的寫與讀。外掛格式要經外掛的宿主（`plugins::host::Host`），由呼叫端給。
pub struct Steps<'a> {
    pub write: &'a WriteFn<'a>,
    /// 寫出時偏移換算進時間（字幕格式；外掛格式沒有偏移標籤時，extension-and-abi §2.5）。
    pub offset_baked: bool,
    pub read: &'a ReadFn<'a>,
}

/// 讀 → 寫成 `via` → 讀回來 → 比（formats/README §6）。CLI 的 `roundtrip`、樣本測試、屬性測試共用。
/// 只用內建格式；外掛格式用 [`roundtrip_with`]。
///
/// # Errors
/// 寫出失敗（WriteError）、讀回來失敗（資源上限），或格式還沒有 reader／writer。
pub fn roundtrip(
    doc: &Document,
    from: crate::formats::FormatId,
    via: crate::formats::FormatId,
    recognize_back: Option<&crate::recognize::Options>,
) -> Result<Roundtrip, RoundtripError> {
    use crate::formats::FormatId;
    use crate::plugins::host::Found;
    let write = |o: &crate::formats::write::WriteOptions| crate::formats::write_as(doc, o, None);
    let read = |b: &[u8], o: &crate::formats::read::ReadOptions| crate::formats::read_as(via, b, o);
    let steps = Steps {
        write: &write,
        offset_baked: matches!(via, FormatId::Srt | FormatId::Vtt | FormatId::Ass),
        read: &read,
    };
    roundtrip_with(
        doc,
        &Found::Builtin(from),
        &Found::Builtin(via),
        &steps,
        recognize_back,
    )
}

/// 往返，格式可以是外掛格式（extension-and-abi §2；ir-reference §10 的語意相等）。
/// - 寫檔選項照原檔的寫法（`WriteOptions::from_source`）；外掛格式只用和格式無關的那些
///   （LRC 系列專用的選項本程式不交給外掛，所以行尾的守護空格不比）；
/// - 用寫出的編碼讀回來（編碼會不會認錯由寫出後的偵測看，README §8.5）；
/// - `recognize_back`：讀回來要跑的辨識；沒給而寫出了雙行的假名行、或有非主軌時跑自動分軌（README §6、§8.4）；
/// - 時間照原值比：精度下降要列在會失去的資訊裡（那些位置不比），沒列的就是不同；
///   外掛宣告的往返等級（lossless、semantic、lossy）不放寬比對，lossy 也要把失去的列出來（ir-reference §9）。
///
/// # Errors
/// 寫出失敗（WriteError）、讀回來失敗（資源上限、外掛失敗），或格式還沒有 reader／writer。
pub fn roundtrip_with(
    doc: &Document,
    from: &crate::plugins::host::Found,
    via: &crate::plugins::host::Found,
    steps: &Steps<'_>,
    recognize_back: Option<&crate::recognize::Options>,
) -> Result<Roundtrip, RoundtripError> {
    use crate::formats::FormatId;
    use crate::formats::read::ReadOptions;
    use crate::formats::write::WriteOptions;
    use crate::plugins::host::Found;
    let builtin = |f: &Found| match f {
        Found::Builtin(b) => Some(*b),
        Found::Ext(_) => None,
    };
    let is = |f: &Found, x: FormatId| builtin(f) == Some(x);
    let subtitle = |f: &Found| {
        matches!(
            builtin(f),
            Some(FormatId::Srt | FormatId::Vtt | FormatId::Ass)
        )
    };
    let opts = WriteOptions::from_source(doc, builtin(via).unwrap_or(FormatId::A2));
    let written = (steps.write)(&opts)
        .ok_or(RoundtripError::NotImplemented)?
        .map_err(RoundtripError::Write)?;
    let back_opts = ReadOptions {
        encoding: Some((opts.encoding, crate::encoding::Method::Specified)),
        ..ReadOptions::default()
    };
    let bytes = written
        .files
        .first()
        .map_or(&[][..], |f| f.bytes.as_slice());
    let mut read = (steps.read)(bytes, &back_opts)
        .ok_or(RoundtripError::NotImplemented)?
        .map_err(RoundtripError::Read)?;
    let dual = crate::recognize::Options {
        split: true,
        ..crate::recognize::Options::default()
    };
    // 寫出了雙行的假名行、或有非主軌（翻譯、羅馬字寫成成對的行）時，讀回來要跑自動分軌（README §6 第 3 點、§8.4）
    let split_back = writes_kana_lines(doc, opts.reading.dual())
        || doc
            .tracks
            .iter()
            .any(|t| t.role != crate::ir::TrackRole::Main);
    let rec = recognize_back.or(split_back.then_some(&dual));
    if let Some(o) = rec {
        crate::recognize::run(&mut read.document, &read.origins, o);
    }
    let cmp = CompareOptions {
        unit: 0,
        cross_format: via != from,
        trailing_ws: opts.guard_space && builtin(via).is_some() && !subtitle(via),
        drop_unwritten: subtitle(via) && via != from,
        offset_applied: steps.offset_baked,
        sort_by_start: is(via, FormatId::Vtt)
            && via != from
            && !doc
                .source
                .as_ref()
                .is_some_and(|s| s.options.contains_key("vtt.unsorted")),
        drop_passthrough: via != from && (subtitle(via) || subtitle(from)),
        skip: written
            .losses
            .iter()
            .flat_map(|l| l.positions.clone())
            .collect(),
        extra_after: unmerged_kana(doc, &written.losses),
        lost_lines: lost_track_lines(doc, &written.losses),
        unwritten: written
            .losses
            .iter()
            .filter(|l| matches!(l.code.as_str(), "loss.unpaired_line" | "loss.untimed"))
            .flat_map(|l| l.positions.iter().filter_map(|p| p.line))
            .collect(),
        meta_lost: written
            .losses
            .iter()
            .any(|l| l.code == "loss.meta" && l.positions.len() < l.count),
        unread_part: is(via, FormatId::Ass),
        unread_emphasis: subtitle(via) && opts.emphasis_bold,
        rejoin_units: is(via, FormatId::Ass) && opts.reading.ruby(),
    };
    let diffs = compare(doc, &read.document, &cmp);
    Ok(Roundtrip {
        written,
        back: read.document,
        diffs,
    })
}

/// 偏移換算進時間：所有時間加上偏移（負的當 0），拿掉偏移。
fn apply_offset(doc: &Document) -> Document {
    let mut d = doc.clone();
    let off = d.meta.offset.take().map_or(0, |o| i64::from(o.ms.get()));
    crate::time::for_each_time(&mut d, |m, _| {
        if let Some(v) = m {
            let t = (i64::from(v.get()) + off).clamp(0, i64::from(Ms::MAX));
            *m = Ms::new(u32::try_from(t).unwrap_or(Ms::MAX));
        }
    });
    d
}

/// 拿掉沒有寫出的行（`gone`），再拿掉沒有字的非主軌（剛新增、還沒放東西的也是：沒有東西可寫，也就沒有東西可比）。
/// 不必拿時 None。
fn only_written(d: &Document, gone: &[Id]) -> Option<Document> {
    let keep = |t: &crate::ir::Track| {
        t.role == crate::ir::TrackRole::Main
            || t.lines
                .iter()
                .any(|l| l.words.iter().any(|w| !w.text.trim().is_empty()))
    };
    if gone.is_empty() && d.tracks.iter().all(keep) {
        return None;
    }
    let mut d = d.clone();
    for t in &mut d.tracks {
        t.lines.retain(|l| !gone.contains(&l.id));
    }
    d.tracks.retain(keep);
    Some(d)
}

/// 比兩份文件。
pub fn compare(a: &Document, b: &Document, opts: &CompareOptions) -> Vec<String> {
    if !opts.lost_lines.is_empty() {
        let (a2, b2) = without_lost(a, b, &opts.lost_lines);
        return compare(
            &a2,
            &b2,
            &CompareOptions {
                lost_lines: Vec::new(),
                ..opts.clone()
            },
        );
    }
    let (a2, b2) = (only_written(a, &opts.unwritten), only_written(b, &[]));
    if a2.is_some() || b2.is_some() {
        let opts = CompareOptions {
            unwritten: Vec::new(),
            ..opts.clone()
        };
        return compare(a2.as_ref().unwrap_or(a), b2.as_ref().unwrap_or(b), &opts);
    }
    if opts.offset_applied && a.meta.offset.is_some() {
        let shifted = apply_offset(a);
        return compare(
            &shifted,
            b,
            &CompareOptions {
                offset_applied: false,
                ..opts.clone()
            },
        );
    }
    let mut out = Vec::new();
    let u = opts.unit;
    // 會失去的資訊列到的行整行不比（單位的切分點、時間都可能跟著變）
    let skip_line = |id: Id| opts.skip.iter().any(|s| s.line == Some(id));
    // Meta
    let (ma, mb) = (&a.meta, &b.meta);
    let fields = [
        (
            "title",
            format!("{:?}", ma.title),
            format!("{:?}", mb.title),
        ),
        (
            "title_display",
            format!("{:?}", ma.title_display),
            format!("{:?}", mb.title_display),
        ),
        (
            "artists",
            format!("{:?}", ma.artists),
            format!("{:?}", mb.artists),
        ),
        (
            "album",
            format!("{:?}", ma.album),
            format!("{:?}", mb.album),
        ),
        ("by", format!("{:?}", ma.by), format!("{:?}", mb.by)),
        (
            "edited_by",
            format!("{:?}", ma.edited_by),
            format!("{:?}", mb.edited_by),
        ),
        (
            "length_ms",
            format!("{:?}", ma.length_ms),
            format!("{:?}", mb.length_ms),
        ),
        (
            "credits",
            format!("{:?}", ma.credits),
            format!("{:?}", mb.credits),
        ),
        (
            "offset",
            format!("{:?}", ma.offset.as_ref().map(|o| o.ms)),
            format!("{:?}", mb.offset.as_ref().map(|o| o.ms)),
        ),
    ];
    // 換格式時，檔頭標籤列入會失去的，結構化欄位不比（README §6）
    let meta_lost =
        opts.cross_format && (opts.meta_lost || opts.skip.iter().any(|s| s.tag.is_some()));
    for (name, x, y) in fields {
        if x != y && !meta_lost {
            out.push(format!("meta.{name}: {x} != {y}"));
        }
    }
    if !opts.cross_format && header_set(a) != header_set(b) {
        out.push("meta.tags differ".into());
    }
    // 軌
    if a.tracks.len() != b.tracks.len() {
        out.push(format!(
            "track count: {} != {}",
            a.tracks.len(),
            b.tracks.len()
        ));
        return out;
    }
    let pos = (
        kept_index(a, opts, Some(&skip_line)),
        kept_index(b, opts, None),
    );
    for (ti, (ta, tb)) in a.tracks.iter().zip(&b.tracks).enumerate() {
        // 換格式時軌的名稱與語言不比（格式寫不出、又不在會失去的分類裡，README §6）
        let lang_name = |t: &crate::ir::Track| (t.lang.clone(), t.name.clone());
        if ta.role != tb.role || (!opts.cross_format && lang_name(ta) != lang_name(tb)) {
            out.push(format!("track {ti}: role, language or name differ"));
        }
        let (mut la_all, mut lb_all) = (
            kept(&ta.lines, opts, Some(&skip_line)),
            kept(&tb.lines, opts, None),
        );
        if ta.role == crate::ir::TrackRole::Main && !opts.extra_after.is_empty() {
            let mut rest = lb_all.into_iter();
            let mut v = Vec::new();
            for (_, la) in &la_all {
                v.extend(rest.next());
                if opts.extra_after.contains(&la.id) {
                    rest.next();
                }
            }
            v.extend(rest);
            lb_all = v;
        }
        if opts.sort_by_start {
            la_all.sort_by_key(|(_, l)| {
                l.start
                    .or_else(|| l.words.iter().find_map(|w| w.start))
                    .map_or(u32::MAX, |m| m.get())
            });
        }
        if la_all.len() != lb_all.len() {
            out.push(format!(
                "track {ti}: line count {} != {}",
                la_all.len(),
                lb_all.len()
            ));
            continue;
        }
        for ((li, la), (_, lb)) in la_all.into_iter().zip(lb_all) {
            if skip_line(la.id) {
                continue;
            }
            let at = format!("track {ti} line {li}");
            compare_line(a, b, la, lb, u, opts, &pos, &at, &mut out);
        }
    }
    out
}

/// 照 a 的單位把 b 相鄰的單位併回去（formats/ass §7.5、§7.10：ルビ只蓋住單位的一部分時，寫出時那個單位
/// 切成前段、讀音段、後段幾個音節）：文字接起來、開始取第一段、結束取最後一段；讀音的範圍換回併之前的
/// 座標，讀音段不是第一段而且開始和單位不同時，那個開始是讀音第一段的開始（切分的時間）。對不上時 None。
fn rejoin(la: &Line, lb: &Line) -> Option<Line> {
    let mut words = Vec::new();
    let mut k = 0usize;
    for wa in &la.words {
        let first = k;
        let mut text = String::new();
        while text.len() < wa.text.len() {
            text.push_str(&lb.words.get(k)?.text);
            k += 1;
        }
        if text != wa.text || k == first {
            return None;
        }
        let pieces = &lb.words[first..k];
        let mut w = pieces[0].clone();
        w.text = text;
        w.end = pieces.last()?.end;
        if pieces.len() > 1 {
            w.readings.clear();
            let mut off = 0u32;
            for p in pieces {
                let len = u32::try_from(p.text.chars().count()).ok()?;
                for r in &p.readings {
                    let mut r = r.clone();
                    let (f, t) = r.base.map_or((0, len), |b| (b.from, b.to));
                    r.base = Some(crate::ir::Base {
                        from: off + f,
                        to: off + t,
                    });
                    if p.start != w.start && p.start.is_some() {
                        if r.segments.is_empty() {
                            r.segments.push(crate::ir::Segment {
                                text: r.text.clone(),
                                start: p.start,
                            });
                        } else {
                            r.segments[0].start = p.start;
                        }
                    }
                    w.readings.push(r);
                }
                off += len;
            }
        }
        words.push(w);
    }
    if k != lb.words.len() {
        return None;
    }
    let mut l = lb.clone();
    l.words = words;
    Some(l)
}

#[allow(clippy::too_many_arguments)]
fn compare_line(
    a: &Document,
    b: &Document,
    la: &Line,
    lb: &Line,
    u: u32,
    opts: &CompareOptions,
    pos: &(KeptIndex, KeptIndex),
    at: &str,
    out: &mut Vec<String>,
) {
    if la.kind != lb.kind {
        // 沒有字也沒有時間的行寫成空行，讀回來是原樣保留的空行：同一個意思
        let blank = |l: &Line| {
            l.start.is_none()
                && l.words
                    .iter()
                    .all(|w| w.start.is_none() && w.text.trim().is_empty())
                && (l.kind != LineKind::Passthrough
                    || l.raw.as_deref().is_none_or(|r| r.trim().is_empty()))
        };
        if !(blank(la) && blank(lb)) {
            out.push(format!("{at}: kind differs"));
        }
        return;
    }
    if la.kind == LineKind::Passthrough {
        if la.raw != lb.raw {
            out.push(format!("{at}: passthrough text differs"));
        }
        return;
    }
    let texts = |l: &Line| l.words.iter().map(|w| w.text.clone()).collect::<Vec<_>>();
    let joined;
    let lb = match (opts.rejoin_units && texts(la) != texts(lb))
        .then(|| rejoin(la, lb))
        .flatten()
    {
        Some(l) => {
            joined = l;
            &joined
        }
        None => lb,
    };
    // 只有空白的行（清空畫面用）：讀回來行尾的空白不留，兩邊都沒有看得到的字就一樣
    let unseen = |l: &Line| l.words.iter().all(|w| w.text.trim().is_empty());
    if texts(la) != texts(lb) && unseen(la) && unseen(lb) {
        let own = |l: &Line| l.start.or_else(|| l.words.iter().find_map(|w| w.start));
        if round(own(la), u) != round(own(lb), u) {
            out.push(format!("{at}: head of an empty line differs"));
        }
        return;
    }
    if texts(la) != texts(lb) {
        out.push(format!(
            "{at}: units differ: {:?} != {:?}",
            texts(la),
            texts(lb)
        ));
        return;
    }
    // 行頭與第一個單位的開始：比有效值（沒有時取行頭）。
    // 非主軌的行沒有自己的時間＝跟著配對的主行走（ir-reference §12.1 第 1 項）：寫出時照主行寫出的時間寫、
    // 讀回來變成自己的時間——比的是「讀回來仍跟著它的配對主行」，主行自己的時間另外比（捨入列在主行上）
    let own = |l: &Line| l.start.or_else(|| l.words.iter().find_map(|w| w.start));
    let paired = |d: &Document, l: &Line| {
        l.pair
            .and_then(|p| locate(d, p))
            .and_then(|(ti, li)| own(&d.tracks[ti].lines[li]))
    };
    let follows = own(la).is_none() && la.pair.is_some();
    let follows_ok = own(lb).is_none() || round(own(lb), u) == round(paired(b, lb), u);
    let head = |l: &Line| round(own(l), u);
    if follows {
        if !follows_ok {
            out.push(format!("{at}: head no longer follows its pair"));
        }
    } else if head(la) != head(lb) {
        out.push(format!("{at}: head {:?} != {:?}", head(la), head(lb)));
    }
    // 換格式時，原本沒有明寫的行尾、寫出時推算出來的不算不同
    let end_differs = round(la.end, u) != round(lb.end, u);
    if end_differs && !(opts.cross_format && la.end.is_none()) {
        out.push(format!("{at}: line end differs"));
    }
    // 有沒有和單位不同的讀音時間
    let mut own_times = false;
    for (wi, (wa, wb)) in la.words.iter().zip(&lb.words).enumerate() {
        let start = |l: &Line, i: usize| {
            let w = &l.words[i];
            if i == 0 {
                // 行頭沒有時間時，寫出的行頭是第一個有時間的單位的
                round(w.start.or_else(|| own(l)), u)
            } else {
                round(w.start, u)
            }
        };
        // 跟著配對主行走的行：第一個單位的開始和行頭一起看（上面）
        let starts_differ = if follows && wi == 0 {
            !follows_ok
        } else {
            start(la, wi) != start(lb, wi)
        };
        // 換格式時，原本沒有明寫的單位結束、寫出時補出來的不算不同（例：ASS-6 的整行掃光）；
        // 明寫結束等於讀回來隱含的結束（下一個單位的開始，最後一個單位是行尾）而沒有寫出的也不算——
        // 分冊的 writer 正規化表標「否（效果相同）」的差異（README §6；webvtt §7、ass §7.4）
        let implied = if wi + 1 < lb.words.len() {
            start(lb, wi + 1)
        } else {
            round(lb.end, u)
        };
        let end_differs = round(wa.end, u) != round(wb.end, u)
            && !(opts.cross_format && wa.end.is_none())
            && !(opts.cross_format && wb.end.is_none() && round(wa.end, u) == implied);
        if starts_differ || end_differs {
            // 只帶數字（毫秒），不帶文字：本機私有測試的報告也能照印
            let ms = |v: Option<u32>| v.map_or_else(|| "-".to_string(), |x| x.to_string());
            out.push(format!(
                "{at} unit {wi}: times differ (start {} vs {}, end {} vs {})",
                ms(start(la, wi)),
                ms(start(lb, wi)),
                ms(round(wa.end, u)),
                ms(round(wb.end, u))
            ));
        }
        let part_differs = !opts.unread_part && wa.part != wb.part;
        let emphasis_differs = !opts.unread_emphasis && wa.emphasis != wb.emphasis;
        if part_differs || emphasis_differs {
            out.push(format!("{at} unit {wi}: part or emphasis differs"));
        }
        // 讀音第一段的開始和單位的開始同一刻：寫不寫都一樣（效果相同），不算
        let rd = |r: &crate::ir::Reading, unit: Option<u32>| {
            let mut pos = 0usize;
            let mut segs = Vec::new();
            for s in &r.segments {
                let at = round(s.start, u);
                if at.is_some() && !(pos == 0 && at == unit) {
                    segs.push((pos, at));
                }
                pos += s.text.chars().count();
            }
            (r.text.clone(), r.base, r.span, segs)
        };
        // 換格式時：假名行照抄底下的字、時間也和那個字一樣，讀回來會記成一份讀音；和沒有讀音是同一個意思
        let copied = |w: &crate::ir::Word, r: &(String, Option<crate::ir::Base>, u32, Vec<_>)| {
            opts.cross_format && r.3.is_empty() && r.2 == 1 && {
                let chars: Vec<char> = w.text.chars().collect();
                let (from, to) =
                    r.1.map_or((0, chars.len()), |b| (b.from as usize, b.to as usize));
                chars
                    .get(from..to)
                    .is_some_and(|x| x.iter().collect::<String>() == r.0)
            }
        };
        let mut ra: Vec<_> = wa.readings.iter().map(|r| rd(r, start(la, wi))).collect();
        let mut rb: Vec<_> = wb.readings.iter().map(|r| rd(r, start(lb, wi))).collect();
        ra.retain(|r| !copied(wa, r));
        rb.retain(|r| !copied(wb, r));
        own_times |= ra.iter().chain(&rb).any(|r| !r.3.is_empty());
        if ra != rb {
            out.push(format!("{at} unit {wi}: readings differ: {ra:?} != {rb:?}"));
        }
        if !opts.cross_format {
            let attrs = |w: &crate::ir::Word| {
                w.format_attrs
                    .iter()
                    .filter(|(k, _)| *k != "reading_raw" && *k != "reading_raw_basis")
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect::<Vec<_>>()
            };
            if attrs(wa) != attrs(wb) {
                out.push(format!("{at} unit {wi}: format attributes differ"));
            }
        }
    }
    // 「假名行另外打」而每一段都和單位同一刻、也沒有自己的行尾：和「跟著主行」效果相同
    // （換格式時：假名行的行尾和主行一樣，明寫和沒寫是同一個意思）
    let row_end = |l: &Line| {
        round(l.reading_end, u).filter(|e| !(opts.cross_format && Some(*e) == round(l.end, u)))
    };
    let own_end = row_end(la).is_some() || row_end(lb).is_some();
    if (la.reading_timing != lb.reading_timing && (own_times || own_end))
        || row_end(la) != row_end(lb)
        || la.reading_unaligned != lb.reading_unaligned
    {
        out.push(format!("{at}: kana line timing differs"));
    }
    if la.marks != lb.marks || singers(a, &la.singers) != singers(b, &lb.singers) {
        out.push(format!("{at}: marks or singers differ"));
    }
    if la.pair.and_then(|p| pos.0.get(&p)) != lb.pair.and_then(|p| pos.1.get(&p)) {
        out.push(format!("{at}: pair differs"));
    }
    if opts.trailing_ws && la.trailing_ws != lb.trailing_ws {
        out.push(format!("{at}: trailing whitespace differs"));
    }
}
