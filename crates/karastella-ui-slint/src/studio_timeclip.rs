//! 複製時間（Qt 版 `timeclip.py`）：選取範圍（沒有範圍時：選在單位上＝那一個單位；
//! 選在行頭、行尾＝那一整行）的時間記在這份文件的工作狀態（核心 `Session::copy_times`；不進系統剪貼簿、不存檔）。
//! 「特殊貼上（只貼時間）」：貼法兩項＋平移四項、
//! 影響預覽的摘要、一個都沒對上時改問照順序貼、只複製一站時直接寫、打點貼上；這裡是畫面共用的小函式，接線在 `studio_app.rs`。

use std::cell::Cell;

use karastella_core::edit::selection::Station;
use karastella_core::edit::session::{
    PasteHow, PasteTimesPlan, Session, TimeClip, TimeClipRefusal,
};

/// 平移方式在對話框裡的順序（Qt 版 `MODES`）：對齊選取的字、每一行對齊行頭、播放頭、照原本。
pub const MODE_TARGET: usize = 0;
pub const MODE_PERLINE: usize = 1;
pub const MODE_PLAYHEAD: usize = 2;
pub const MODE_ORIGINAL: usize = 3;

thread_local! {
    /// 貼法與平移方式記住上次（同一次執行；PV-475，同 Qt 版 `LAST`）。打點貼上的貼法也照這裡（PV-471）。
    static LAST: Cell<(PasteHow, usize)> = const { Cell::new((PasteHow::SameText, MODE_TARGET)) };
}

/// 上次選的（貼法, 平移方式）。
#[must_use]
pub fn last() -> (PasteHow, usize) {
    LAST.with(Cell::get)
}

/// 記下這次選的。
pub fn remember(how: PasteHow, mode: usize) {
    LAST.with(|l| l.set((how, mode)));
}

/// 選取的那一站的名稱與它現在的時間（Qt 版 `station_text`）：（「行頭」／「行尾」／「「字」的開始」, 毫秒）；沒有選取時都是 None。
#[must_use]
pub fn station_text(s: &Session) -> (Option<String>, Option<i64>) {
    let sel = s.selection();
    let Some((_track, line)) = sel.line else {
        return (None, None);
    };
    let Some(v) = s.row_of_line(line).and_then(|r| s.row_view(r)) else {
        return (None, None);
    };
    match sel.station {
        Station::Head => (Some(t("行頭")), v.head),
        Station::End => (Some(t("行尾")), v.end),
        Station::Unit(i) => v.units.get(i).map_or((None, None), |u| {
            (Some(t("「{0}」的開始").replace("{0}", &u.text)), u.start)
        }),
        _ => (None, None),
    }
}

/// 「照相同的字(&W)：相同的字才貼…」這種一句拆成（選項, 細節）：照第一個全形或半形冒號切（譯文也是這樣寫），拿掉助記符。
#[must_use]
pub fn split_label(src: &str) -> (String, String) {
    let plain = crate::plain(src);
    for sep in ["：", ": "] {
        if let Some((a, b)) = plain.split_once(sep) {
            return (a.trim().to_string(), b.trim().to_string());
        }
    }
    (plain, String::new())
}

/// 對話框第一行：複製了幾行、幾個單位（好幾段時加「N 段，逐段貼到選取的各段」）。
#[must_use]
pub fn info_note(clip: &TimeClip) -> String {
    let mut s = t("已複製 {0} 行、{1} 個單位的時間。")
        .replace("{0}", &clip.lines().to_string())
        .replace("{1}", &clip.units().to_string());
    if clip.segments() > 1 {
        s += &t("（{0} 段，逐段貼到選取的各段）").replace("{0}", &clip.segments().to_string());
    }
    s
}

/// 平移方式的細節字（同 Qt 版 `notes`）：選取的那一站與時間、每一行照上一行、播放頭的時間（沒有音訊時說明）。
#[must_use]
pub fn mode_details(station: &(Option<String>, Option<i64>), playhead: Option<i64>) -> Vec<String> {
    let target = match station {
        (Some(name), at) => t("選取：{0} {1}").replace("{0}", name).replace(
            "{1}",
            &at.map_or_else(|| t("（沒有時間）"), crate::studio_table::time_text),
        ),
        (None, _) => String::new(),
    };
    vec![
        target,
        t("沒有時間的行依上一行"),
        playhead.map_or_else(|| t("（沒有載入音訊）"), crate::studio_table::time_text),
        String::new(),
    ]
}

/// 影響預覽的一列：（行號, 這一行照上一行）與畫面上的列。
pub fn preview_rows(
    s: &Session,
    p: &PasteTimesPlan,
) -> (Vec<(String, bool)>, Vec<crate::studio_impact::Row>) {
    let mut labels = Vec::new();
    let mut rows = Vec::new();
    for x in &p.items {
        let label = s
            .row_of_line(x.line)
            .and_then(|r| s.row_view(r))
            .map_or_else(
                || "?".to_string(),
                |v| crate::studio_table::row_of(&v, None).number.to_string(),
            );
        labels.push((label.clone(), x.inherited));
        let mut notes = Vec::new();
        if x.inherited {
            notes.push(t("依上一行（此行沒有時間）"));
        }
        if !x.unmatched.is_empty() {
            notes.push(t("未對上：{0}").replace("{0}", &x.unmatched.join("、")));
        }
        if x.skipped > 0 {
            notes.push(t("略過 {0} 站（早於 0 或會逆序）").replace("{0}", &x.skipped.to_string()));
        }
        if x.carried > 0 {
            notes.push(
                t("隨開始平移 {0} 個結束或讀音的時間").replace("{0}", &x.carried.to_string()),
            );
        }
        rows.push(crate::studio_impact::Row {
            line: label,
            place: if x.text.is_empty() {
                "—".into()
            } else {
                x.text.clone()
            },
            before: "—".into(),
            after: t("貼了 {0} 個").replace("{0}", &x.matched.to_string()),
            // 一個都沒貼的行：「略過」，不寫「修改」（Qt 版同）
            result: if x.matched > 0 {
                crate::studio_impact::Outcome::Modified
            } else {
                crate::studio_impact::Outcome::Skipped
            },
            lost: "—".into(),
            choice: if notes.is_empty() {
                t("全部對上")
            } else {
                notes.join("；")
            },
            pick: crate::studio_impact::Pick::None,
            jump: Some((x.line, None)),
            readings: 0,
        });
    }
    (labels, rows)
}

/// 影響預覽最上面兩行（Qt 版 `_summary`）：貼法、平移方式與量（每一行各自時寫範圍、照上一行的行）；貼了幾個、沒對上幾個、略過幾站。
#[must_use]
pub fn summary(
    p: &PasteTimesPlan,
    how: PasteHow,
    mode: usize,
    labels: &[(String, bool)],
) -> String {
    let how_text = match how {
        PasteHow::SameText => t("依相同的字"),
        PasteHow::InOrder => t("依順序"),
    };
    let mode_text = match mode {
        MODE_PERLINE => t("每一行對齊目標行原本的行頭"),
        MODE_PLAYHEAD => t("平移到播放頭"),
        MODE_ORIGINAL => t("依原本的時間"),
        _ => t("對齊選取的字"),
    };
    let (lo, hi) = p.delta_range;
    let mut shift = if lo == hi {
        format!("{lo:+} ms")
    } else {
        format!("{lo:+}～{hi:+} ms")
    };
    let inherited: Vec<&str> = labels
        .iter()
        .filter(|x| x.1)
        .map(|x| x.0.as_str())
        .collect();
    if !inherited.is_empty() {
        shift += &t("；第 {0} 行依上一行").replace("{0}", &inherited.join("、"));
    }
    let line1 = t("貼法：{0}　平移：{1}（{2}）")
        .replace("{0}", &how_text)
        .replace("{1}", &mode_text)
        .replace("{2}", &shift);
    let mut line2 =
        t("已貼上 {0} 個、未對上 {1} 個（列於右側）；平移後早於 0、晚於歌曲長度或會造成時間逆序的不寫入。")
            .replace("{0}", &p.matched().to_string())
            .replace("{1}", &p.clip_unmatched.to_string());
    if p.skipped() > 0 {
        line2 += &t("略過 {0} 站。").replace("{0}", &p.skipped().to_string());
    }
    // 複製來沒有、原本就有的時間也動了：一定要寫出來
    if p.carried() > 0 {
        line2 += &t("原有的 {0} 個結束或讀音的時間隨開始平移。")
            .replace("{0}", &p.carried().to_string());
    }
    format!("{line1}\n{line2}")
}

/// 一個都沒對上的說明（Qt 版 `_offer_order`）：複製來的開頭與目標從哪一行起，問要不要照順序貼。
#[must_use]
pub fn no_match_body(s: &Session, clip: &TimeClip) -> String {
    let (name, _at) = station_text(s);
    let target = s
        .selection()
        .line
        .and_then(|(_t, line)| s.row_of_line(line))
        .and_then(|r| s.row_view(r))
        .map(|v| {
            let text: String = v
                .units
                .iter()
                .map(|u| u.text.as_str())
                .collect::<String>()
                .chars()
                .take(8)
                .collect();
            t("第 {0} 行「{1}…」")
                .replace("{0}", &crate::studio_table::row_of(&v, None).number)
                .replace("{1}", &text)
        });
    format!(
        "{}\n\n{}",
        refusal_text(TimeClipRefusal::NoMatch),
        t("複製的內容為「{0}…」（{1} 行、{2} 個單位），\n目標自{3}起沒有相同的文字。\n\n要改為依順序貼上（不比對文字，逐站對應）嗎？")
            .replace("{0}", &clip.head_text(8))
            .replace("{1}", &clip.lines().to_string())
            .replace("{2}", &clip.units().to_string())
            .replace("{3}", &target.or(name).unwrap_or_default())
    )
}

/// 只有一站直接寫上去之後的狀態列（PV-472）：「「字」的開始 ← 00:03.250（Ctrl+Z 復原）」。
#[must_use]
pub fn single_text(station: &(Option<String>, Option<i64>)) -> String {
    t("{0} ← {1}（Ctrl+Z 復原）")
        .replace("{0}", station.0.as_deref().unwrap_or(""))
        .replace(
            "{1}",
            &station
                .1
                .map(crate::studio_table::time_text)
                .unwrap_or_default(),
        )
}

/// 打點貼上之後的狀態列（PV-471）。
#[must_use]
pub fn tap_paste_text(matched: usize, ms: i64) -> String {
    t("打點貼上：{0} 個時間，從 {1} 起（Ctrl+Z 復原）")
        .replace("{0}", &matched.to_string())
        .replace("{1}", &crate::studio_table::time_text(ms))
}

fn t(s: &str) -> String {
    crate::tc("TimeClip", "", s)
}

/// 複製好了的說明（狀態列）。
#[must_use]
pub fn copied_text(units: usize) -> String {
    crate::tf(
        "TimeClip",
        "已複製 {0} 個單位的時間；請選取目標的第一個字，再使用「特殊貼上」（Ctrl+Shift+V）。",
        &[&units.to_string()],
    )
}

/// 做不了的原因（同 Qt 版 `refusal_text`）。
#[must_use]
pub fn refusal_text(r: TimeClipRefusal) -> String {
    match r {
        TimeClipRefusal::NoSelection => t("先選一段（單位或幾行）。"),
        TimeClipRefusal::NoTimes => t("選到的地方沒有任何時間可以複製。"),
        TimeClipRefusal::Empty => {
            t("尚未複製時間：請先選取一段，再使用「編輯 ▸ 複製時間」（Ctrl+Shift+C）。")
        }
        TimeClipRefusal::NoTargetTime => {
            t("目標的第一個字沒有時間：請改用「平移到播放頭」，或先為該字打點。")
        }
        TimeClipRefusal::Negative => t("平移後會早於 0 或晚於歌曲長度，貼不上。"),
        TimeClipRefusal::NoMatch => t("沒有相同的字可以貼。"),
        TimeClipRefusal::SegmentMismatch => t("複製來的段數和目標選的段數不同。"),
        TimeClipRefusal::Unchanged => t("無法對應任何一個字，或貼上後沒有變化。"),
        TimeClipRefusal::Stale => t("文件已變更，請重新執行。"),
        TimeClipRefusal::ReadOnly => t("此文件僅供檢視，無法修改。"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_refusal_has_a_text() {
        for r in [
            TimeClipRefusal::ReadOnly,
            TimeClipRefusal::NoSelection,
            TimeClipRefusal::NoTimes,
            TimeClipRefusal::Empty,
            TimeClipRefusal::NoTargetTime,
            TimeClipRefusal::Negative,
            TimeClipRefusal::NoMatch,
            TimeClipRefusal::SegmentMismatch,
            TimeClipRefusal::Unchanged,
            TimeClipRefusal::Stale,
        ] {
            assert!(!refusal_text(r).is_empty());
        }
        assert!(copied_text(3).contains('3'));
    }
}
