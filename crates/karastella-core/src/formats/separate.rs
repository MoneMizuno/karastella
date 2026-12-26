//! 字幕格式的另存翻譯檔（README §8.2「翻譯輸出＝另存」；srt §9、webvtt §6.8、ass §7.11：同一種格式、
//! 同樣的規則）。
//!
//! 主檔拿掉選定的翻譯、羅馬字軌（沒選到的照「不輸出」列入會失去）；每一條選定的軌另組一份文件——主軌只留
//! 骨架（ASS 的 Script Info、樣式等區段與事件區段的標頭；其他格式沒有），那條軌的行不配對、沒有自己的時間時
//! 借配對主行的有效時間——用同一個 writer 照「各自一個 cue」寫。WebVTT 的檔頭換成那條軌的 `Language:`，
//! 勾了「寫出語言標記」時每個 cue 用那條軌的 lang（另存檔是新檔，webvtt §6.8）。

use crate::formats::FormatId;
use crate::formats::ass_read::known_header;
use crate::formats::sublayout;
use crate::formats::write::{
    FileRole, Loss, OutFile, SubtitleLayout, TrackSelect, TranslationOutput, WriteError,
    WriteOptions, WriteOutput,
};
use crate::ir::{Document, LineKind, Ms, TagOrigin, TrackRole};
use crate::time::{TimeContext, TimeIndex, TrackTimes, offset_of};

type Writer = fn(&Document, &WriteOptions, Option<&[u8]>) -> Result<WriteOutput, WriteError>;

/// 翻譯輸出是「另存」的字幕格式寫檔。
pub(crate) fn write(
    doc: &Document,
    opts: &WriteOptions,
    writer: Writer,
) -> Result<WriteOutput, WriteError> {
    let picks = sublayout::selected_tracks(doc, opts);
    let mut main_doc = doc.clone();
    main_doc.tracks = doc
        .tracks
        .iter()
        .enumerate()
        .filter(|(i, _)| !picks.contains(i))
        .map(|(_, t)| t.clone())
        .collect();
    let main_opts = WriteOptions {
        translation: TranslationOutput::None,
        ..*opts
    };
    let mut out = writer(&main_doc, &main_opts, None)?;
    let suffixes = sublayout::separate_suffixes(doc, &picks);
    for (&ti, suffix) in picks.iter().zip(suffixes) {
        let d = derived(doc, ti, opts);
        let o = WriteOptions {
            translation: TranslationOutput::Inline,
            tracks: TrackSelect::All,
            subtitle_layout: SubtitleLayout::Separate,
            ..*opts
        };
        let w = writer(&d, &o, None)?;
        if let Some(f) = w.files.into_iter().next() {
            out.files.push(OutFile {
                role: FileRole::Translation(doc.tracks[ti].id),
                suffix: Some(suffix),
                ..f
            });
        }
        // 模擬讀回只看行內的翻譯、羅馬字（README §8.4）：另存檔只有那一條軌，讀回來是主軌是預期的
        let losses = w
            .losses
            .into_iter()
            .filter(|l| l.code != "loss.track")
            .collect();
        merge_losses(&mut out.losses, losses);
        for n in w.notices {
            if !n.code.starts_with("export.readback") && !out.notices.contains(&n) {
                out.notices.push(n);
            }
        }
    }
    Ok(out)
}

/// 另存那一條軌用的文件。
fn derived(doc: &Document, ti: usize, opts: &WriteOptions) -> Document {
    let src = &doc.tracks[ti];
    let same_format = doc
        .source
        .as_ref()
        .is_some_and(|s| s.format == opts.format.as_str());
    let lang = src.lang.clone();
    let off = offset_of(doc);
    let index = TimeIndex::new(doc);
    let times = TrackTimes::new(
        doc,
        src,
        TimeContext::without_audio(doc).with_cap(opts.last_word_cap_ms),
    )
    .indexed(&index);
    let ms = |v: i64| u32::try_from((v - off).max(0)).ok().and_then(Ms::new);
    let mut lines = Vec::new();
    for (k, l) in src.lines.iter().enumerate() {
        let mut l = l.clone();
        // 沒有自己的時間（或結束）時借配對主行的有效時間（README §10.3），之後不再配對
        let own = l.start.or_else(|| l.words.iter().find_map(|w| w.start));
        if l.kind == LineKind::Lyric
            && l.pair.is_some()
            && let Some(ct) = times.cue_times(k)
        {
            if own.is_none() {
                l.start = ms(ct.start);
            }
            if l.end.is_none() {
                l.end = ms(ct.end);
            }
        }
        l.pair = None;
        // 同格式的 WebVTT：勾了「寫出語言標記」時每個 cue 用這條軌的 lang（其他來源由主軌的 lang 帶）
        if opts.format == FormatId::Vtt
            && opts.lang_tags
            && same_format
            && let Some(x) = &lang
            && !l.format_attrs.contains_key("vtt.lang")
        {
            l.format_attrs.insert("vtt.lang".into(), x.clone());
        }
        lines.push(l);
    }
    let mut track = src.clone();
    track.lines = lines;
    // 主軌的骨架：ASS 留事件區段以外的區段，與事件區段的標頭、`Format:`
    let mut d = doc.clone();
    let main_idx = doc.tracks.iter().position(|t| t.role == TrackRole::Main);
    let mut main = main_idx.map_or_else(
        || {
            serde_json::from_value::<crate::ir::Track>(serde_json::json!({
                "id": doc.next_id.get(), "role": "main"
            }))
            .expect("track")
        },
        |i| doc.tracks[i].clone(),
    );
    let mut section = "";
    main.lines.retain(|l| {
        if opts.format != FormatId::Ass || !same_format || l.kind != LineKind::Passthrough {
            return false;
        }
        let first = l
            .raw
            .as_deref()
            .and_then(|r| r.split('\n').next())
            .unwrap_or("");
        if let Some(h) = known_header(first) {
            section = h;
            return true;
        }
        section != "[events]"
            || first
                .trim_start()
                .to_ascii_lowercase()
                .starts_with("format:")
    });
    main.lang = lang.clone();
    d.tracks = vec![main, track];
    // WebVTT 的檔頭：`Language:` 換成這條軌的 lang（沒有 lang 時那一行不寫；主檔沒有時不新增）
    if opts.format == FormatId::Vtt {
        d.meta.tags = doc
            .meta
            .tags
            .iter()
            .filter_map(|t| {
                if t.origin == TagOrigin::Vtt && t.key.eq_ignore_ascii_case("language") {
                    lang.as_ref().map(|x| {
                        let mut t = t.clone();
                        t.value = x.clone();
                        t.raw = Some(format!("{}: {x}", t.key));
                        t
                    })
                } else {
                    Some(t.clone())
                }
            })
            .collect();
    }
    d
}

/// 合併會失去的資訊（同一類、同一個位置只列一次）。
fn merge_losses(into: &mut Vec<Loss>, from: Vec<Loss>) {
    for l in from {
        match into.iter_mut().find(|x| x.code == l.code) {
            Some(x) => {
                for p in l.positions {
                    if !x.positions.contains(&p) {
                        x.positions.push(p);
                    }
                }
                x.count = x.positions.len();
            }
            None => into.push(l),
        }
    }
    into.sort_by(|a, b| a.code.cmp(&b.code));
}
