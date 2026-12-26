//! 讀音的指令（studio-ui §2.2「歌詞 ▸ 讀音 ▸」「檢視 ▸ 讀音顯示 ▸」；Qt 版 `apps/karastella_studio/readings.py`）。
//! 讀音顯示三選一、ルビ ↔ 雙行轉換，與三個指令（假名行時間、自動對齊假名、清除讀音的時間）
//! 都沒有自己的畫面：顯示是選單的三個勾選，其餘走既有的影響預覽。
//!
//! - **讀音顯示**（`view.reading.none`／`ruby`／`twoLine`）：存在專案的工作狀態（和隱藏軌一樣，不進復原歷史、
//!   不算未存變更），歌詞表、時間軸、預覽都照它。「ルビ ↔ 雙行轉換」（`lyric.reading.toggleDisplay`）就是在
//!   ルビ 和雙行對照之間切換顯示（和 Qt 版一樣，不動文件）。
//! - **假名行時間：共用主行 ↔ 獨立**（`kanaTiming`）：`kana_timing_plan`；改回共用會丟行尾與第一段的時間、
//!   改成獨立會把時間寫成實際值，有對不齊的整行假名的行略過。
//! - **自動對齊假名**（`autoAlign`）：`kana_align_plan`；對不上的行列出來、略過。
//! - **清除讀音的時間…**（`clearTimes`）：`reading_clear_times_plan`，作用在選取的行。
//! - **輸入整行假名（雙行）…**（`twoLine`）：對話框預先填入目前的假名行（`kana_line_text`），每打一個字就
//!   `kana_line_plan` 即時試算——中間的清單是「每個單位 → 對到的假名」，底下寫幾處沒有讀音、覆寫幾份、會丟幾個時間；
//!   對不上這一行時寫明、「套用」停用。會覆寫既有讀音或丟時間時，按套用先開影響預覽。
//! - **輸入ルビ…**（`ruby`）：核心 `ruby_target` 給起始內容（選取的單位文字、已有的讀音與每個字的開始、
//!   第一個字的時間是不是單位的開始），畫面上可以改親文字的字範圍、讀音、每個字的開始時間（留空＝那個字併進前一段）；
//!   每改一次就 `ruby_plan` 即時試算，看不懂（範圍不對、格數不合、時間超出範圍）時寫明、「套用」停用。
//!   畫面的字範圍是 1 起，核心收 0 起的半開區間（`from < to ≤ 字數`），在這裡換算。
//! - **從全假名文字檔匯入…**（`import`）：挑一個檔（預設工作目錄）→ 把它當歌詞檔讀進來、取每一行的文字當假名行
//!   （[`kana_lines_of`]）→ `kana_import_plan` → **一律先預覽**（對到的行與沒對到的假名行都列出來）。
//!   挑檔與讀檔要主視窗接上（[`Reading::enable_import`]，和「翻譯」面板的編輯同一種做法）：
//!   沒接時按下去只寫一句，不會去碰檔案系統。
//! - **分割行切在跨單位ルビ中間**（IR-6）：核心的分割碰到這種情況會回 `LineRefusal::CrossingReading`，
//!   這時用 [`crossing_at`] 查那份ルビ、[`open_cross_reading`] 問怎麼處理（拆成兩邊各自的讀音／取消此ルビ），
//!   選好之後把 [`CrossChoice`] 交回呼叫端，由它再走一次分割（`LineAction::SplitWith`）——
//!   **動文件的還是行的指令那一邊，這裡只負責問**。
//! - 這些都是「試算 → 會丟或有略過時開影響預覽 → 按套用才 `reading_commit`（照修訂號）」，一步復原。
//! - **整行假名的試算與套用是公開的**（[`kana_preview`]、[`Reading::apply_kana_line`]）：Qt 版那個常駐的「讀音」面板
//!   在 Rust 版由別的模組做（`studio_readingpanel`），它和這裡「輸入整行假名」的對話框走同一份邏輯，不會變成兩套判斷。

use std::cell::RefCell;
use std::rc::Rc;

use karastella_core::edit::selection::Station;
use karastella_core::edit::session::{CrossChoice, ReadingPlan, ReadingRefusal, Session};
use karastella_core::ir::Id;
use karastella_core::project::ReadingDisplay;

use slint::{ComponentHandle, Model};

use crate::studio_tracks::short;
use crate::studio_transform::plain;

/// 這個模組做的指令。
pub const IDS: &[&str] = &[
    "view.reading.none",
    "view.reading.ruby",
    "view.reading.twoLine",
    "lyric.reading.toggleDisplay",
    "lyric.reading.kanaTiming",
    "lyric.reading.autoAlign",
    "lyric.reading.clearTimes",
    "lyric.reading.twoLine",
    "lyric.reading.ruby",
    "lyric.reading.import",
];

fn t(s: &str) -> String {
    plain(crate::tc("Readings", "", s))
}

/// 「檢視 ▸ 讀音顯示 ▸」的三個指令 → 要換成哪一種顯示。
#[must_use]
pub fn display_of(id: &str) -> Option<ReadingDisplay> {
    match id {
        "view.reading.none" => Some(ReadingDisplay::None),
        "view.reading.ruby" => Some(ReadingDisplay::Ruby),
        "view.reading.twoLine" => Some(ReadingDisplay::DualLine),
        _ => None,
    }
}

/// 作用在選取的那一行的指令：翻譯、羅馬字的行不掛讀音，選在那裡時停用（studio-ui §1.9「編輯」）。
const LINE_IDS: [&str; 5] = [
    "lyric.reading.ruby",
    "lyric.reading.twoLine",
    "lyric.reading.autoAlign",
    "lyric.reading.kanaTiming",
    "lyric.reading.clearTimes",
];

/// 選取在翻譯、羅馬字的行上嗎。
#[must_use]
pub fn on_paired(s: &Session) -> bool {
    use karastella_core::ir::TrackRole;
    let at = s.selection().line.map(|(t, _)| t);
    s.document().tracks.iter().any(|t| {
        Some(t.id) == at && matches!(t.role, TrackRole::Translation | TrackRole::Romanization)
    })
}

/// 指令能不能用：有開著的文件、不在打點模式（讀音顯示本身打點模式中也能換，只是不動文件）。
/// `paired`：選取在翻譯、羅馬字的行上。
#[must_use]
pub fn enabled(id: &str, has_session: bool, tapping: bool, paired: bool) -> bool {
    if !IDS.contains(&id) || !has_session || (paired && LINE_IDS.contains(&id)) {
        return false;
    }
    // 換顯示不動文件，打點模式中也可以
    display_of(id).is_some() || id == "lyric.reading.toggleDisplay" || !tapping
}

/// 做不了的原因（Qt 版 `refusal_text`）。
#[must_use]
pub fn refusal_text(r: ReadingRefusal) -> String {
    match r {
        ReadingRefusal::ReadOnly => t("此文件僅供檢視，無法修改。"),
        ReadingRefusal::NoSelection => t("先選一行。"),
        ReadingRefusal::NotReadingTrack => t("翻譯、羅馬字軌的行不掛讀音。"),
        // 句子照 Qt 版 readings.refusal_text
        ReadingRefusal::NoUnaligned => t("沒有未對齊的整行假名。"),
        ReadingRefusal::NotAligned => {
            t("輸入的假名與這一行的原文不一致：請檢查是否漏打或多打了字。")
        }
        ReadingRefusal::Unchanged => t("讀音沒有變。"),
        ReadingRefusal::OnlyUnaligned => {
            t("選取的行有未對齊的整行假名，假名行時間一律為獨立：請先使用「自動對齊假名」。")
        }
        ReadingRefusal::CrossLine => t("ルビ的親文字不得跨行：請選取同一行內的單位。"),
        ReadingRefusal::HasUnaligned => t("這一行有未對齊的整行假名：請先使用「自動對齊假名」。"),
        ReadingRefusal::BadRange => t("親文字的範圍或時間的格數不對。"),
        ReadingRefusal::BadTime => t("時間扣除全曲偏移後為負值，或超出範圍。"),
        ReadingRefusal::BadSplit => crate::studio_seg::reading_refusal_text(r),
        ReadingRefusal::Stale => t("文件已變更，請重新執行。"),
    }
}

/// 輸入整行假名：這個 refusal 之下照樣開對話框（讓你改打的假名），其餘只寫狀態列。
#[must_use]
pub fn can_open(r: ReadingRefusal) -> bool {
    matches!(
        r,
        ReadingRefusal::NotAligned | ReadingRefusal::Unchanged | ReadingRefusal::BadRange
    )
}

/// 每個單位對到的假名寫成一句：有讀音的寫「原文（讀音）」，以「｜」隔開（Qt 版 `units_text`）。
#[must_use]
pub fn units_text(units: &[(String, Vec<String>)]) -> String {
    units
        .iter()
        .map(|(u, kana)| {
            if kana.is_empty() {
                u.clone()
            } else {
                t("{0}（{1}）")
                    .replace("{0}", u)
                    .replace("{1}", &kana.join("・"))
            }
        })
        .collect::<Vec<_>>()
        .join(t("｜").as_str())
}

/// 輸入的整行假名對到哪裡：對不上的那一段寫成「【原文 ↔ 假名】」（dialogs §6「對不齊的地方標出」；Qt 版 `spans_text`）。
#[must_use]
pub fn spans_text(spans: &[(String, String, bool)]) -> String {
    let dash = |s: &str| {
        if s.is_empty() {
            "—".to_string()
        } else {
            s.to_string()
        }
    };
    spans
        .iter()
        .map(|(text, kana, misfit)| {
            if *misfit {
                t("【{0} ↔ {1}】")
                    .replace("{0}", &dash(text))
                    .replace("{1}", &dash(kana))
            } else if kana.is_empty() {
                text.clone()
            } else {
                t("{0}（{1}）").replace("{0}", text).replace("{1}", kana)
            }
        })
        .collect::<Vec<_>>()
        .join(t("｜").as_str())
}

/// 輸入整行假名的套用鈕：影響寫在鈕上（Qt 版 `apply_label`）。
#[must_use]
pub fn kana_apply_label(counts: Option<(usize, usize, usize)>) -> String {
    let plain_apply = || t("套用(&A)");
    let Some((unread, overwritten, lost)) = counts else {
        return plain_apply();
    };
    let mut parts = Vec::new();
    if unread > 0 {
        parts.push(t("{0} 處無讀音").replace("{0}", &unread.to_string()));
    }
    let mut rest = Vec::new();
    if overwritten > 0 {
        rest.push(t("覆寫 {0} 份讀音").replace("{0}", &overwritten.to_string()));
    }
    if lost > 0 {
        rest.push(t("捨棄 {0} 個時間").replace("{0}", &lost.to_string()));
    }
    if !rest.is_empty() {
        parts.push(rest.join(t("、").as_str()));
    }
    if parts.is_empty() {
        return plain_apply();
    }
    t("套用（{0}）(&A)").replace("{0}", &parts.join(t("；").as_str()))
}

/// 輸入整行假名的對話框底下那一句（幾處沒有讀音、覆寫幾份、會丟幾個時間；都是 0 時空字串）。
#[must_use]
pub fn kana_note(unread: usize, overwritten: usize, lost: usize) -> String {
    let mut parts = Vec::new();
    if unread > 0 {
        parts.push(t("{0} 處無讀音").replace("{0}", &unread.to_string()));
    }
    if overwritten > 0 {
        parts.push(t("覆寫 {0} 份讀音").replace("{0}", &overwritten.to_string()));
    }
    if lost > 0 {
        parts.push(t("將捨棄 {0} 個時間").replace("{0}", &lost.to_string()));
    }
    parts.join(t("、").as_str())
}

/// 輸入整行假名、輸入ルビ的影響預覽的說明。
fn overwrite_note(overwritten: usize) -> String {
    t("覆寫 {0} 份讀音。").replace("{0}", &overwritten.to_string())
}

/// 為什麼要問那份ルビ怎麼辦（Qt 版 CrossReadingDialog 的 `mode`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrossMode {
    /// 分割行切在它中間
    Split,
    /// 原地改字刪掉被它蓋到的頭／尾的單位（刪掉的那一段讀音丟掉、其餘留在剩下的單位）
    DeleteHead,
    DeleteTail,
}

/// 跨過切點的那一份ルビ（「這份ルビ的處理方式」對話框要的東西）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Crossing {
    pub mode: CrossMode,
    /// 那份讀音的文字
    pub text: String,
    /// 它有幾個字（分割點最多到字數減一）
    pub chars: usize,
    /// 它有幾個逐字時間（取消此ルビ時會跟著不見）
    pub times: usize,
    /// 帶時間的段從第幾個字開始（讀音文字的字序；Qt 版綁定 crossing_reading 的 timed）
    pub timed: Vec<usize>,
    /// 這一行的讀音時間是共用的（不是假名行時間獨立）
    pub shared: bool,
}

/// 選取的那一行。
fn selected_line(s: &Session) -> Option<&karastella_core::ir::Line> {
    let (tid, lid) = s.selection().line?;
    let track = s.document().tracks.iter().find(|t| t.id == tid)?;
    track.lines.iter().find(|l| l.id == lid)
}

/// 選取的地方切下去會跨過哪一份ルビ（不會跨、或選取不是單位時 None）。
#[must_use]
pub fn crossing_at(s: &Session) -> Option<Crossing> {
    let Station::Unit(i) = s.selection().station else {
        return None;
    };
    let line = selected_line(s)?;
    let bound = karastella_core::edit::readings::unit_spans(&line.words)
        .get(i)?
        .0;
    let (_, reading) = karastella_core::edit::readings::crossing(line, bound)?;
    Some(crossing_of(line, reading, CrossMode::Split))
}

/// 選取的那一行改成 `text`，是不是「刪掉被跨單位ルビ蓋到的頭或尾的單位、其他字沒變」：是的話回那份ルビ。
#[must_use]
pub fn deletion_at(s: &Session, text: &str) -> Option<Crossing> {
    let line = selected_line(s)?;
    let (_, reading, head) = karastella_core::edit::readings::deletion_cut(line, text)?;
    let mode = if head {
        CrossMode::DeleteHead
    } else {
        CrossMode::DeleteTail
    };
    Some(crossing_of(line, reading, mode))
}

fn crossing_of(
    line: &karastella_core::ir::Line,
    reading: karastella_core::ir::Reading,
    mode: CrossMode,
) -> Crossing {
    let mut timed = Vec::new();
    let mut at = 0;
    for seg in &reading.segments {
        if seg.start.is_some() {
            timed.push(at);
        }
        at += seg.text.chars().count();
    }
    Crossing {
        mode,
        chars: reading.text.chars().count(),
        times: timed.len(),
        timed,
        shared: line.reading_timing == karastella_core::ir::ReadingTiming::Shared,
        text: reading.text,
    }
}

/// 開「分割行切在跨單位ルビ中間」「刪掉被ルビ蓋到的單位」的對話框（照 Qt 版 CrossReadingDialog）。`on_choice`：
/// 選好之後把處理方式交回去（分割行用 `LineAction::SplitWith`、改字用 `SegAction::EditTextCut` 再做一次）；按取消什麼都不做。
/// 回傳對話框，呼叫端要留著它，不然畫面會消失。
pub fn open_cross_reading(
    cross: &Crossing,
    on_choice: impl Fn(CrossChoice) + 'static,
) -> Result<crate::StudioCrossReadingDialog, slint::PlatformError> {
    use std::cell::Cell;
    use std::rc::Rc;
    let lo = |s: &str| crate::studio_transform::plain(crate::tc("LineOps", "", s));
    let raw = |s: &str| crate::tc("LineOps", "", s);
    let dlg = crate::StudioCrossReadingDialog::new()?;
    let mode = cross.mode;
    let splitting = mode == CrossMode::Split;
    dlg.set_text(crate::CrossReadingText {
        title: lo(if splitting {
            "分割行"
        } else {
            "刪除ルビ涵蓋的單位"
        })
        .into(),
        question: raw(if splitting {
            "分割位置位於跨單位的ルビ「{0}」中間。請選擇此ルビ的處理方式。"
        } else {
            "刪除的單位位於跨單位的ルビ「{0}」之下。請選擇此ルビ的處理方式。"
        })
        .replace("{0}", &cross.text)
        .into(),
        cut: raw(if splitting {
            "拆成兩邊各自的讀音：選讀音的分割點(&S)"
        } else {
            "拆開：移除刪除單位對應的讀音，保留其餘；選取讀音的分割點(&S)"
        })
        .into(),
        // 勾選框與按鈕的字留著助記符（KCheck／KButton 畫面拿掉「&」）
        keep: crate::tc(
            "LineOps",
            "",
            "後段讀音第一個假名的時間：改為假名行時間獨立並保留(&K)",
        )
        .into(),
        drop: crate::tc("LineOps", "", "取消此ルビ（連同其時間）(&R)").into(),
        cancel: lo(if splitting {
            "取消（不分割）"
        } else {
            "取消（不改）"
        })
        .into(),
        apply: raw(if splitting {
            "分割(&A)"
        } else {
            "繼續(&A)"
        })
        .into(),
    });
    let pieces: Vec<slint::SharedString> = cross
        .text
        .chars()
        .map(|c| slint::SharedString::from(c.to_string()))
        .collect();
    dlg.set_pieces(slint::ModelRc::new(slint::VecModel::from(pieces)));
    // 只有一個字的讀音拆不開：只能取消此ルビ
    let one_char = cross.chars <= 1;
    dlg.set_can_cut(!one_char);
    dlg.set_how_index(i32::from(one_char));
    dlg.set_keep(true);
    let chosen: Rc<Cell<Option<usize>>> = Rc::default();
    let (n_gaps, timed, shared) = (
        cross.chars.saturating_sub(1),
        cross.timed.clone(),
        cross.shared,
    );
    // 畫面照目前的選擇更新：分割條、「留著」要不要出現、說明、「分割」能不能按
    let refresh = {
        let (wk, chosen) = (dlg.as_weak(), chosen.clone());
        Rc::new(move || {
            let Some(d) = wk.upgrade() else { return };
            let cutting = d.get_how_index() == 0;
            let c = chosen.get();
            let gaps: Vec<crate::SplitGap> = (0..n_gaps)
                .map(|g| crate::SplitGap {
                    chosen: c == Some(g),
                    caret: false,
                })
                .collect();
            d.set_gaps(slint::ModelRc::new(slint::VecModel::from(gaps)));
            // 切在第 g 個分割點＝後段從第 g+1 個字開始；那個字本來有時間、讀音時間是共用的，才要問留不留
            // （刪掉的是尾時，後段跟著刪掉的單位丟掉，不必問）
            d.set_show_keep(
                cutting
                    && shared
                    && mode != CrossMode::DeleteTail
                    && c.is_some_and(|g| timed.contains(&(g + 1))),
            );
            d.set_note(
                if cutting && c.is_none() {
                    lo(match mode {
                        CrossMode::Split => {
                            "在讀音上選一個分割點（前面的留在這一行、後面的到下一行）。"
                        }
                        CrossMode::DeleteHead => {
                            "請在讀音上選取分割點（之前的部分隨刪除的單位移除，之後的部分保留）。"
                        }
                        CrossMode::DeleteTail => {
                            "請在讀音上選取分割點（之前的部分保留，之後的部分隨刪除的單位移除）。"
                        }
                    })
                } else if !cutting {
                    lo("此ルビ與其逐字時間將被移除，套用前會列出。")
                } else {
                    String::new()
                }
                .into(),
            );
            d.set_can_apply(!cutting || c.is_some());
        })
    };
    refresh();
    let (wk, r) = (dlg.as_weak(), refresh.clone());
    dlg.on_how_clicked(move |h| {
        if let Some(d) = wk.upgrade() {
            d.set_how_index(h);
            r();
        }
    });
    let (c2, r) = (chosen.clone(), refresh.clone());
    dlg.on_gap_clicked(move |g| {
        let g = usize::try_from(g).ok();
        // 只選一個：再點同一個＝取消
        c2.set(if c2.get() == g { None } else { g });
        r();
    });
    let r = refresh.clone();
    dlg.on_changed(move || r());
    let (wk, c3) = (dlg.as_weak(), chosen.clone());
    dlg.on_apply(move || {
        let Some(d) = wk.upgrade() else { return };
        let choice = if d.get_how_index() == 0 {
            let Some(g) = c3.get() else { return };
            CrossChoice::Cut {
                at: g + 1,
                keep: d.get_show_keep() && d.get_keep(),
            }
        } else {
            CrossChoice::Drop
        };
        let _ = crate::window_stack::hide(&d);
        on_choice(choice);
    });
    let wk = dlg.as_weak();
    dlg.on_cancel(move || {
        if let Some(d) = wk.upgrade() {
            let _ = crate::window_stack::hide(&d);
        }
        crate::studio_impact::resync();
    });
    crate::studio_impact::resync_on_close(&dlg);
    let _ = crate::window_stack::show(&dlg);
    crate::raise(dlg.window());
    Ok(dlg)
}

/// 把一個檔的位元組當歌詞檔讀進來，取主歌詞每一行的文字當假名行（Qt 版綁定的 `kana_file_lines` 同一套做法）。
/// 看不出格式、讀不出來、或沒有主歌詞軌時回空的。
#[must_use]
pub fn kana_lines_of(bytes: &[u8], ext: &str) -> Vec<String> {
    let det = karastella_core::formats::sniff::detect(bytes, ext);
    let Some(format) = det.format else {
        return Vec::new();
    };
    let Some(Ok(out)) = karastella_core::formats::read_as(
        format,
        bytes,
        &karastella_core::formats::read::ReadOptions::default(),
    ) else {
        return Vec::new();
    };
    let Some(main) = out.document.main_track() else {
        return Vec::new();
    };
    main.lines
        .iter()
        .map(|l| l.words.iter().map(|w| w.text.as_str()).collect::<String>())
        .filter(|x| !x.trim().is_empty())
        .collect()
}

/// 整行假名的試算（「輸入整行假名」的對話框與常駐的讀音面板共用）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KanaPreview {
    /// 每個單位 → 對到的假名
    pub units: Vec<(String, Vec<String>)>,
    /// 「3 處沒有讀音、覆寫 2 份讀音、會丟 5 個時間」；都沒有時空字串
    pub note: String,
    /// 對不上這一行之類的說法；空字串＝沒問題
    pub warn: String,
    /// （幾處沒有讀音, 覆寫幾份, 丟幾個時間）；做不了時 None
    pub counts: Option<(usize, usize, usize)>,
    /// 能不能套用（＝`warn` 是空的）
    pub ok: bool,
    pub revision: u64,
    /// 會覆寫既有讀音或丟時間（套用前要先開影響預覽）
    pub needs_review: bool,
}

/// 試算「打這一行假名會變成什麼」（「輸入整行假名」的對話框、常駐的讀音面板都用這一份）。
pub fn kana_preview(s: &mut Session, text: &str) -> KanaPreview {
    match s.kana_line_plan(text) {
        Ok(plan) => KanaPreview {
            units: plan.units.clone(),
            note: kana_note(plan.unread, plan.overwritten, plan.lost),
            warn: String::new(),
            counts: Some((plan.unread, plan.overwritten, plan.lost)),
            ok: true,
            revision: plan.revision,
            needs_review: plan.needs_review,
        },
        Err(e) => KanaPreview {
            units: Vec::new(),
            note: String::new(),
            warn: {
                let spans = if e == ReadingRefusal::NotAligned {
                    s.kana_line_spans(text)
                } else {
                    Vec::new()
                };
                if spans.iter().any(|x| x.2) {
                    format!("{}\n{}", refusal_text(e), spans_text(&spans))
                } else {
                    refusal_text(e)
                }
            },
            counts: None,
            ok: false,
            revision: s.revision(),
            needs_review: false,
        },
    }
}

/// 時間填進輸入框的字（沒有＝空的：留空的意思是那個字併進前一段）。
#[must_use]
pub fn time_field(v: Option<i64>) -> String {
    v.map(crate::studio_table::time_text).unwrap_or_default()
}

/// 一行的文字（歌詞表上看到的；查不到時空字串）。
#[must_use]
pub fn line_text(s: &Session, line: Id) -> String {
    s.row_of_line(line)
        .and_then(|r| s.row_view(r))
        .map(|v| v.units.iter().map(|u| u.text.as_str()).collect::<String>())
        .unwrap_or_default()
}

/// 影響預覽的一列（讀音的指令）：行號、那一行的文字或「讀音」、改前、改後、丟幾個時間。
fn row(
    s: &Session,
    line: Option<Id>,
    place: String,
    before: String,
    after: String,
    lost: usize,
) -> crate::studio_impact::Row {
    use crate::studio_impact::{Outcome, Pick, Row};
    Row {
        line: line.map_or_else(|| "—".into(), |id| crate::studio_table::line_label(s, id)),
        place,
        before,
        after,
        result: if lost > 0 {
            Outcome::Loses
        } else {
            Outcome::Modified
        },
        lost: if lost > 0 {
            t("{0} 個時間").replace("{0}", &lost.to_string())
        } else {
            "—".into()
        },
        choice: "—".into(),
        pick: Pick::None,
        jump: line.map(|id| (id, None)),
        readings: 0,
    }
}

/// 預覽裡的文字（沒有文字時「—」）。
fn text_or_dash(text: &str) -> String {
    if text.is_empty() {
        "—".into()
    } else {
        short(text, 40)
    }
}

/// 試算換成影響預覽的列（`id`＝指令）：每一行一列。
#[must_use]
pub fn rows(s: &Session, id: &str, plan: &ReadingPlan) -> Vec<crate::studio_impact::Row> {
    use crate::studio_impact::Outcome;
    let mut out = Vec::new();
    match id {
        // 假名行時間：改成獨立，或改回共用（行尾與第一段的時間會丟）
        "lyric.reading.kanaTiming" => {
            let (from, to) = match plan.to {
                Some(karastella_core::ir::ReadingTiming::Shared) => (t("獨立"), t("共用主行")),
                _ => (t("共用主行"), t("獨立")),
            };
            for x in &plan.timing {
                let after = if x.skipped { &from } else { &to };
                let place = text_or_dash(&x.text);
                let mut r = row(s, Some(x.line), place, from.clone(), after.clone(), x.lost);
                if x.skipped {
                    r.result = Outcome::Skipped;
                    r.choice = t("有未對齊的整行假名，維持獨立");
                }
                out.push(r);
            }
        }
        // 自動對齊假名
        "lyric.reading.autoAlign" => {
            for (line, text, ok, lost) in &plan.aligned {
                let after = if *ok {
                    t("已對齊至各單位")
                } else {
                    t("仍未對齊")
                };
                let before = t("未對齊的整行假名");
                let mut r = row(s, Some(*line), text_or_dash(text), before, after, *lost);
                if !ok {
                    r.result = Outcome::Skipped;
                }
                out.push(r);
            }
        }
        // 從全假名文字檔匯入：對到的行，與沒有對到任何一行的假名行
        "lyric.reading.import" => {
            for (line, kana, _, lost) in &plan.aligned {
                let before = readings_now(s, *line);
                let after = short(kana, 40);
                out.push(row(s, Some(*line), t("讀音"), before, after, *lost));
            }
            for kana in &plan.unmatched {
                let place = t("沒有對應的行");
                let mut r = row(s, None, place, "—".into(), short(kana, 40), 0);
                r.result = Outcome::Skipped;
                out.push(r);
            }
        }
        // 清除讀音的時間（選取範圍、一行，或一個單位）：文字留著
        _ => out.extend(plan.timing.iter().map(|x| {
            let (before, after) = (t("讀音有逐字時間"), t("只有讀音的文字"));
            row(
                s,
                Some(x.line),
                text_or_dash(&x.text),
                before,
                after,
                x.lost,
            )
        })),
    }
    out
}

/// 輸入整行假名、輸入ルビ的影響預覽：這一行原本的讀音 → 打的字。
fn typed_rows(
    s: &Session,
    line: Id,
    before: &str,
    after: String,
    lost: usize,
) -> Vec<crate::studio_impact::Row> {
    vec![row(
        s,
        Some(line),
        t("讀音"),
        text_or_dash(before),
        after,
        lost,
    )]
}

/// 這一行現在的讀音（會被覆寫的）；只有未對齊的整行假名時寫那一句，都沒有時「—」。
fn readings_now(s: &Session, line: Id) -> String {
    let units = s.line_readings(line);
    if units.iter().any(|u| !u.1.is_empty()) {
        return short(&units_text(&units), 40);
    }
    let unaligned = s
        .document()
        .tracks
        .iter()
        .flat_map(|t| &t.lines)
        .any(|l| l.id == line && l.reading_unaligned.is_some());
    if unaligned {
        t("未對齊的整行假名")
    } else {
        "—".into()
    }
}

/// 指令的標題（預覽的視窗標題、狀態列的「{0}：已套用」）。
#[must_use]
pub fn title(id: &str) -> String {
    match id {
        crate::studio_validation::CLEAR_UNIT_READING_TIMES => t("清除此字讀音的時間"),
        "lyric.reading.kanaTiming" => t("假名行時間"),
        "lyric.reading.autoAlign" => t("自動對齊假名"),
        "lyric.reading.clearTimes" => t("清除讀音的時間"),
        "lyric.reading.twoLine" => t("輸入整行假名（雙行）"),
        "lyric.reading.ruby" => t("輸入ルビ"),
        "lyric.reading.import" => t("從全假名文字檔匯入"),
        _ => t("讀音"),
    }
}

/// 預覽上方的摘要。
#[must_use]
pub fn summary(id: &str) -> String {
    match id {
        // 改回共用主行會丟時間：先寫會丟什麼（只有這種會開預覽；Qt 版 kana_timing）
        "lyric.reading.kanaTiming" => {
            t("改回共用主行將捨棄假名行的行尾，以及從單位第一個字開始的讀音的第一段時間。")
        }
        "lyric.reading.autoAlign" => t("部分假名的時間位於無法對應的位置，無法保留。"),
        _ => t("讀音的文字將保留，原文單位的時間不變更。"),
    }
}

/// 套用之後狀態列的字（Qt 版各指令的說法）。
#[must_use]
pub fn done_text(id: &str, plan: &ReadingPlan) -> String {
    match id {
        "lyric.reading.kanaTiming" => {
            let to = match plan.to {
                Some(karastella_core::ir::ReadingTiming::Shared) => t("共用主行"),
                _ => t("獨立"),
            };
            t("假名行時間已改為「{0}」。").replace("{0}", &to)
        }
        "lyric.reading.autoAlign" => {
            let ok = plan.aligned.iter().filter(|x| x.2).count();
            t("已對齊 {0} 行；{1} 行仍未對齊。")
                .replace("{0}", &ok.to_string())
                .replace("{1}", &(plan.aligned.len() - ok).to_string())
        }
        "lyric.reading.import" => {
            let n = plan.aligned.iter().filter(|x| x.2).count();
            t("匯入 {0} 行的讀音。").replace("{0}", &n.to_string())
        }
        _ => t("清除了 {0} 個讀音的時間。").replace("{0}", &plan.lost.to_string()),
    }
}

/// 用目前開著的文件做事（沒有開著的文件時不呼叫、回 false）。
pub type WithSession = Rc<dyn Fn(&mut dyn FnMut(&mut Session)) -> bool>;

/// 主視窗交給讀音的指令的東西。
#[derive(Clone)]
pub struct Host {
    pub with_session: WithSession,
    /// 打點模式中
    pub tapping: Rc<dyn Fn() -> bool>,
    /// 文件或顯示改了：歌詞表、預覽、時間軸重畫
    pub changed: Rc<dyn Fn()>,
    /// 狀態列
    pub status: Rc<dyn Fn(&str)>,
    /// 留住開著的影響預覽（主視窗的 `impact_dlg`）
    pub keep_impact: Rc<dyn Fn(crate::StudioImpactDialog)>,
}

/// 挑一個檔（預設工作目錄），挑完再接著做：取消時 None（design/tablet-adaptation §9 A-3）。
pub type PickFile = Rc<dyn Fn(Box<dyn FnOnce(Option<std::path::PathBuf>)>)>;

/// 經沙箱讀一個檔的位元組（讀不到時回要寫給人看的說法）。
pub type ReadBytes = Rc<dyn Fn(&std::path::Path) -> Result<Vec<u8>, String>>;

/// 讀音的指令。
pub struct Reading {
    host: Host,
    /// 從全假名文字檔匯入要用的（主視窗接上才有）
    import: RefCell<Option<(PickFile, ReadBytes)>>,
    /// 開著的「輸入整行假名」與它最後一次試算的修訂號
    kana: RefCell<Option<crate::StudioKanaLineDialog>>,
    /// 開著的「輸入ルビ」與它的每個字的時間、第一個字是不是單位的開始、最後一次試算
    ruby: RefCell<Option<crate::StudioRubyDialog>>,
    ruby_times: RefCell<Vec<Option<i64>>>,
    ruby_fixed: std::cell::Cell<bool>,
    /// 時間看不懂的每一格（第幾個字 → 打的字）：照樣留著給你改，還有任何一格時不能套用
    ruby_bad: RefCell<std::collections::BTreeMap<usize, String>>,
    ruby_rev: std::cell::Cell<u64>,
    ruby_review: std::cell::Cell<bool>,
}

impl Reading {
    #[must_use]
    pub fn new(host: Host) -> Rc<Reading> {
        Rc::new(Reading {
            host,
            import: RefCell::new(None),
            kana: RefCell::new(None),
            ruby: RefCell::new(None),
            ruby_times: RefCell::new(Vec::new()),
            ruby_fixed: std::cell::Cell::new(false),
            ruby_bad: RefCell::default(),
            ruby_rev: std::cell::Cell::new(0),
            ruby_review: std::cell::Cell::new(false),
        })
    }

    fn say(&self, text: &str) {
        (self.host.status)(text);
    }

    /// 現在的讀音顯示（給選單的勾選）。
    #[must_use]
    pub fn display(&self) -> ReadingDisplay {
        let mut d = ReadingDisplay::default();
        (self.host.with_session)(&mut |s: &mut Session| d = s.reading_display());
        d
    }

    /// 分派一個指令；不是這個模組的回 false。
    pub fn run(self: &Rc<Self>, id: &str) -> bool {
        if let Some(d) = display_of(id) {
            self.set_display(d);
            return true;
        }
        match id {
            // ルビ ↔ 雙行轉換：只在這兩種顯示之間切（Qt 版 toggle_display）
            "lyric.reading.toggleDisplay" => {
                let d = if self.display() == ReadingDisplay::DualLine {
                    ReadingDisplay::Ruby
                } else {
                    ReadingDisplay::DualLine
                };
                self.set_display(d);
                true
            }
            "lyric.reading.kanaTiming"
            | "lyric.reading.autoAlign"
            | "lyric.reading.clearTimes"
            | crate::studio_validation::CLEAR_UNIT_READING_TIMES => {
                self.open(id);
                true
            }
            "lyric.reading.twoLine" => {
                self.open_kana_line();
                true
            }
            "lyric.reading.ruby" => {
                self.open_ruby();
                true
            }
            "lyric.reading.import" => {
                self.open_import();
                true
            }
            _ => false,
        }
    }

    /// 換讀音顯示（不進復原歷史、不算未存變更）。
    fn set_display(&self, d: ReadingDisplay) {
        let mut changed = false;
        (self.host.with_session)(&mut |s: &mut Session| {
            if s.reading_display() != d {
                s.set_reading_display(d);
                changed = true;
            }
        });
        if changed {
            (self.host.changed)();
        }
    }

    /// 試算 → 要看的話開影響預覽 → 套用。
    fn open(self: &Rc<Self>, id: &str) {
        if (self.host.tapping)() {
            self.say(&t("打點模式中無法變更讀音。"));
            return;
        }
        let mut out = None;
        (self.host.with_session)(&mut |s: &mut Session| {
            let plan = match id {
                "lyric.reading.kanaTiming" => s.kana_timing_plan(),
                "lyric.reading.autoAlign" => s.kana_align_plan(),
                crate::studio_validation::CLEAR_UNIT_READING_TIMES => {
                    s.reading_clear_unit_times_plan()
                }
                _ => s.reading_clear_times_plan(),
            };
            out = Some(match plan {
                Ok(p) => Ok((
                    rows(s, id, &p),
                    (summary(id), done_text(id, &p)),
                    p.lost,
                    p.needs_review,
                    p.revision,
                )),
                Err(e) => Err(e),
            });
        });
        let (rows, (summary, done), losses, needs_review, rev) = match out {
            Some(Ok(x)) => x,
            Some(Err(e)) => {
                self.say(&refusal_text(e));
                return;
            }
            None => return,
        };
        // 沒有要丟、也沒有要略過的：直接套用（Qt 版同樣的判斷）
        if !needs_review
            && !rows
                .iter()
                .any(|r| r.result == crate::studio_impact::Outcome::Skipped)
        {
            self.commit_as(id, rev, Some(done));
            return;
        }
        let (me, what) = (Rc::downgrade(self), id.to_string());
        // 按鈕上的「N 項」不算略過的
        let count = rows
            .iter()
            .filter(|r| r.result != crate::studio_impact::Outcome::Skipped)
            .count();
        let opened = crate::studio_impact::open(
            &title(id),
            &rows,
            &summary,
            losses,
            Some(count),
            move || {
                if let Some(me) = me.upgrade() {
                    me.commit_as(&what, rev, Some(done.clone()));
                }
            },
            |_| {},
        );
        match opened {
            Ok(d) => (self.host.keep_impact)(d),
            Err(_) => self.say(&t("無法開啟視窗。")),
        }
    }

    /// 輸入整行假名（雙行）…
    /// 開著的「輸入整行假名」「輸入ルビ」（出圖用）。
    #[must_use]
    pub fn dialogs(
        &self,
    ) -> (
        Option<crate::StudioKanaLineDialog>,
        Option<crate::StudioRubyDialog>,
    ) {
        (
            self.kana
                .borrow()
                .as_ref()
                .map(ComponentHandle::clone_strong),
            self.ruby
                .borrow()
                .as_ref()
                .map(ComponentHandle::clone_strong),
        )
    }

    pub fn open_kana_line(self: &Rc<Self>) {
        if (self.host.tapping)() {
            self.say(&t("打點模式中無法變更讀音。"));
            return;
        }
        // 預先填入目前的假名行，順便試探這一行能不能做
        let (mut text, mut why) = (String::new(), None);
        (self.host.with_session)(&mut |s: &mut Session| {
            text = s.kana_line_text().unwrap_or_default();
            if let Err(e) = s.kana_line_plan(&text) {
                why = Some(e);
            }
        });
        if let Some(e) = why.filter(|e| !can_open(*e)) {
            self.say(&refusal_text(e));
            return;
        }
        let Ok(dlg) = crate::StudioKanaLineDialog::new() else {
            self.say(&t("無法開啟視窗。"));
            return;
        };
        dlg.set_text(crate::KanaLineText {
            // 字照 Qt 版 KanaLineDialog
            title: t("輸入整行假名").into(),
            source: t("原文行：").into(),
            kana: crate::tc("Readings", "", "假名行(&K)：").into(),
            note: t("不改這一行的假名行時間模式。").into(),
            cancel: t("取消").into(),
        });
        dlg.set_kana(text.as_str().into());
        let me = Rc::downgrade(self);
        let wk = dlg.as_weak();
        dlg.on_edited(move || {
            if let (Some(me), Some(d)) = (me.upgrade(), wk.upgrade()) {
                me.kana_fill(&d);
            }
        });
        let me = Rc::downgrade(self);
        let wk = dlg.as_weak();
        dlg.on_apply(move || {
            if let (Some(me), Some(d)) = (me.upgrade(), wk.upgrade()) {
                if !d.get_can_apply() {
                    return;
                }
                // 對話框關掉之後就拿不到文字了，先取出來
                let text = d.get_kana().to_string();
                let _ = crate::window_stack::hide(&d);
                *me.kana.borrow_mut() = None;
                me.apply_kana_line(&text);
            }
        });
        let me = Rc::downgrade(self);
        let wk = dlg.as_weak();
        dlg.on_cancel(move || {
            if let Some(d) = wk.upgrade() {
                let _ = crate::window_stack::hide(&d);
            }
            if let Some(me) = me.upgrade() {
                *me.kana.borrow_mut() = None;
            }
        });
        self.kana_fill(&dlg);
        let _ = crate::window_stack::show(&dlg);
        crate::raise(dlg.window());
        *self.kana.borrow_mut() = Some(dlg);
    }

    /// 打的假名改了：重新試算，換清單、說明與能不能套用。
    fn kana_fill(&self, dlg: &crate::StudioKanaLineDialog) {
        let text = dlg.get_kana().to_string();
        let (mut source, mut pv) = (String::new(), None);
        (self.host.with_session)(&mut |s: &mut Session| {
            if let Some((_, line)) = s.selection().line {
                source = line_text(s, line);
            }
            pv = Some(kana_preview(s, &text));
        });
        let Some(pv) = pv else { return };
        // 照 Qt 版：預覽一句（對不上時寫原因）、影響寫在套用鈕上
        dlg.set_source(source.as_str().into());
        dlg.set_preview(
            if pv.ok {
                units_text(&pv.units)
            } else {
                pv.warn.clone()
            }
            .into(),
        );
        dlg.set_apply_text(plain(kana_apply_label(pv.counts)).into());
        dlg.set_can_apply(pv.ok);
    }

    /// 套用一行假名（「輸入整行假名」的對話框與常駐的讀音面板共用）：會覆寫既有讀音或丟時間時先開影響預覽，
    /// 否則直接套用（照修訂號、一步復原）。`text` 是打的整行假名：要不要先給看、照哪一個修訂號，都照這裡重算的這一份，
    /// 不記打字時的試算（兩個畫面各自試算，記一份會拿到另一個畫面的）。
    pub fn apply_kana_line(self: &Rc<Self>, text: &str) {
        let mut out = None;
        (self.host.with_session)(&mut |s: &mut Session| {
            let old = s.kana_line_text().unwrap_or_default();
            let line = s.selection().line.map(|(_, l)| l);
            out = Some(match s.kana_line_plan(text) {
                Ok(plan) => Ok((
                    plan.needs_review.then(|| {
                        line.map(|l| typed_rows(s, l, &old, text_or_dash(text), plan.lost))
                            .unwrap_or_default()
                    }),
                    overwrite_note(plan.overwritten),
                    plan.lost,
                    plan.revision,
                )),
                Err(e) => Err(e),
            });
        });
        let (prows, psummary, plosses, prev) = match out {
            Some(Ok((Some(rows), summary, losses, rev))) => (rows, summary, losses, rev),
            Some(Ok((None, _, _, rev))) => {
                self.commit("lyric.reading.twoLine", rev);
                return;
            }
            Some(Err(e)) => {
                self.say(&refusal_text(e));
                return;
            }
            None => return,
        };
        let (me, text) = (Rc::downgrade(self), text.to_string());
        let count = prows.len();
        match crate::studio_impact::open(
            &t("輸入整行假名（雙行）"),
            &prows,
            &psummary,
            plosses,
            Some(count),
            move || {
                if let Some(me) = me.upgrade() {
                    // 讀音分頁重填時會拿它自己的字試算、換掉核心記著的這一份：照同樣的字再算一次才套用
                    // （文件改過的話修訂號不同，照樣擋下）
                    (me.host.with_session)(&mut |s: &mut Session| {
                        if s.revision() == prev {
                            let _ = s.kana_line_plan(&text);
                        }
                    });
                    me.commit("lyric.reading.twoLine", prev);
                }
            },
            |_| {},
        ) {
            Ok(d) => (self.host.keep_impact)(d),
            Err(_) => self.say(&t("無法開啟視窗。")),
        }
    }

    /// 輸入ルビ…
    pub fn open_ruby(self: &Rc<Self>) {
        if (self.host.tapping)() {
            self.say(&t("打點模式中無法變更讀音。"));
            return;
        }
        let mut target = None;
        (self.host.with_session)(&mut |s: &mut Session| {
            target = Some(s.ruby_target());
        });
        let target = match target {
            Some(Ok(x)) => x,
            Some(Err(e)) => {
                self.say(&refusal_text(e));
                return;
            }
            None => return,
        };
        let Ok(dlg) = crate::StudioRubyDialog::new() else {
            self.say(&t("無法開啟視窗。"));
            return;
        };
        dlg.set_text(crate::RubyText {
            title: t("輸入ルビ").into(),
            parent: t("親文字：").into(),
            // 範圍照 Qt 版 RubyDialog：「從第 [n] 字到第 [m] 字」
            range: String::new().into(),
            from: crate::tc("Readings", "", "從第(&F)").into(),
            to: crate::tc("Readings", "", "字到第(&T)").into(),
            unit: t("字").into(),
            reading: crate::tc("Readings", "", "讀音(&R)：").into(),
            col_char: t("字").into(),
            col_start: t("開始（空＝併進前一段）").into(),
            cancel: t("取消").into(),
            // 按鈕的字留著助記符（KButton 畫面拿掉「&」）
            apply: crate::tc("Readings", "", "套用(&A)").into(),
        });
        let count = i32::try_from(target.text.chars().count())
            .unwrap_or(1)
            .max(1);
        dlg.set_parent_text(target.text.as_str().into());
        dlg.set_char_count(count);
        dlg.set_from_char(1);
        dlg.set_to_char(count);
        dlg.set_reading(target.reading.as_str().into());
        *self.ruby_times.borrow_mut() = target.times.clone();
        self.ruby_fixed.set(target.first_fixed);
        self.ruby_bad.borrow_mut().clear();
        let me = Rc::downgrade(self);
        let wk = dlg.as_weak();
        dlg.on_edited(move || {
            if let (Some(me), Some(d)) = (me.upgrade(), wk.upgrade()) {
                me.ruby_fill(&d);
            }
        });
        let me = Rc::downgrade(self);
        let wk = dlg.as_weak();
        dlg.on_time_edited(move |i, text| {
            if let (Some(me), Some(d)) = (me.upgrade(), wk.upgrade()) {
                let i = usize::try_from(i).unwrap_or(0);
                {
                    let mut times = me.ruby_times.borrow_mut();
                    if let Some(slot) = times.get_mut(i) {
                        let text = text.trim();
                        let mut bad = me.ruby_bad.borrow_mut();
                        bad.remove(&i);
                        *slot = crate::studio_transform::parse_time(text);
                        if slot.is_none() && !text.is_empty() {
                            bad.insert(i, text.to_string());
                        }
                    }
                }
                // 每一列都不換：換了的話正在打的那一格跟著重建，打第一個字就當成 0 秒、焦點也掉了
                me.ruby_check(&d);
            }
        });
        let me = Rc::downgrade(self);
        let wk = dlg.as_weak();
        dlg.on_apply(move || {
            if let (Some(me), Some(d)) = (me.upgrade(), wk.upgrade()) {
                if !d.get_can_apply() {
                    return;
                }
                let args = (
                    d.get_from_char(),
                    d.get_to_char(),
                    d.get_reading().to_string(),
                );
                let _ = crate::window_stack::hide(&d);
                *me.ruby.borrow_mut() = None;
                me.ruby_apply(args.0, args.1, &args.2);
            }
        });
        let me = Rc::downgrade(self);
        let wk = dlg.as_weak();
        dlg.on_cancel(move || {
            if let Some(d) = wk.upgrade() {
                let _ = crate::window_stack::hide(&d);
            }
            if let Some(me) = me.upgrade() {
                *me.ruby.borrow_mut() = None;
            }
        });
        self.ruby_fill(&dlg);
        let _ = crate::window_stack::show(&dlg);
        crate::raise(dlg.window());
        *self.ruby.borrow_mut() = Some(dlg);
    }

    /// 讀音或範圍改了：時間的格數跟著讀音的字數，換每個字一列、重新試算。
    fn ruby_fill(&self, dlg: &crate::StudioRubyDialog) {
        let chars: Vec<String> = dlg.get_reading().chars().map(|c| c.to_string()).collect();
        {
            // 格數跟著字數：多的截掉、少的補空（第一個字是單位的開始時一律不存）
            let mut times = self.ruby_times.borrow_mut();
            times.resize(chars.len(), None);
            if self.ruby_fixed.get() && !times.is_empty() {
                times[0] = None;
            }
        }
        let times = self.ruby_times.borrow().clone();
        // 字刪掉了，那一格也不在了
        let bad = {
            let mut bad = self.ruby_bad.borrow_mut();
            bad.retain(|k, _| *k < chars.len());
            bad.clone()
        };
        let segs: Vec<crate::RubySeg> = chars
            .iter()
            .enumerate()
            .map(|(i, ch)| {
                let fixed = i == 0 && self.ruby_fixed.get();
                crate::RubySeg {
                    ch: ch.as_str().into(),
                    time: match bad.get(&i) {
                        _ if fixed => String::new().into(),
                        Some(typed) => typed.as_str().into(),
                        None => time_field(times.get(i).copied().flatten()).into(),
                    },
                    editable: !fixed,
                    note: if fixed {
                        t("（單位的開始）").into()
                    } else {
                        String::new().into()
                    },
                }
            })
            .collect();
        dlg.set_segs(slint::ModelRc::new(slint::VecModel::from(segs)));
        self.ruby_check(dlg);
    }

    /// 照現在的讀音、範圍與時間重新試算：警示、說明、能不能套用。
    fn ruby_check(&self, dlg: &crate::StudioRubyDialog) {
        let reading = dlg.get_reading().to_string();
        let times = self.ruby_times.borrow().clone();
        // 有好幾格時先說最前面的
        let bad = self.ruby_bad.borrow().keys().next().copied();
        let (from, to) = (dlg.get_from_char(), dlg.get_to_char());
        let (mut warn, mut can) = (String::new(), false);
        (self.host.with_session)(&mut |s: &mut Session| {
            let from0 = usize::try_from(from.max(1) - 1).unwrap_or(0);
            let to0 = usize::try_from(to.max(1)).unwrap_or(1);
            match s.ruby_plan(from0, to0, &reading, &times) {
                Ok(plan) => {
                    self.ruby_rev.set(plan.revision);
                    self.ruby_review.set(plan.needs_review);
                    can = true;
                }
                Err(e) => {
                    warn = refusal_text(e);
                    self.ruby_review.set(false);
                }
            }
        });
        if let Some(k) = bad {
            warn = crate::tf(
                "Readings",
                "第 {0} 個字的時間無效（例：01:23.450）。",
                &[&(k + 1).to_string()],
            );
            can = false;
        }
        dlg.set_warn(warn.into());
        // 讀音留空＝把這個範圍的讀音拿掉
        dlg.set_note(
            if reading.is_empty() && can {
                t("讀音留空＝移除此範圍的讀音。")
            } else {
                String::new()
            }
            .into(),
        );
        dlg.set_can_apply(can);
    }

    /// 按了「套用」：會覆寫或丟時間時先開影響預覽，否則直接套用。
    fn ruby_apply(self: &Rc<Self>, from: i32, to: i32, reading: &str) {
        if !self.ruby_review.get() {
            self.commit("lyric.reading.ruby", self.ruby_rev.get());
            return;
        }
        let times = self.ruby_times.borrow().clone();
        let (from0, to0) = (
            usize::try_from(from.max(1) - 1).unwrap_or(0),
            usize::try_from(to.max(1)).unwrap_or(1),
        );
        let mut out = None;
        (self.host.with_session)(&mut |s: &mut Session| {
            let target = s.ruby_target().ok();
            out = Some(match s.ruby_plan(from0, to0, reading, &times) {
                Ok(plan) => {
                    let after = if reading.is_empty() {
                        t("（移除）")
                    } else {
                        short(reading, 40)
                    };
                    Ok((
                        target
                            .map(|x| typed_rows(s, x.line, &x.reading, after, plan.lost))
                            .unwrap_or_default(),
                        overwrite_note(plan.overwritten),
                        plan.lost,
                        plan.revision,
                    ))
                }
                Err(e) => Err(e),
            });
        });
        let (prows, psummary, plosses, prev) = match out {
            Some(Ok(x)) => x,
            Some(Err(e)) => {
                self.say(&refusal_text(e));
                return;
            }
            None => return,
        };
        let me = Rc::downgrade(self);
        let count = prows.len();
        match crate::studio_impact::open(
            &t("輸入ルビ"),
            &prows,
            &psummary,
            plosses,
            Some(count),
            move || {
                if let Some(me) = me.upgrade() {
                    me.commit("lyric.reading.ruby", prev);
                }
            },
            |_| {},
        ) {
            Ok(d) => (self.host.keep_impact)(d),
            Err(_) => self.say(&t("無法開啟視窗。")),
        }
    }

    /// 測試用：`reading.kana:<假名>`（打字）、`reading.apply`、`reading.cancel`、`reading.dump`；
    /// `reading.ruby:<讀音>`、`reading.rubyTime:<第幾列>:<時間>`、`reading.rubyRange:<從>:<到>`、
    /// `reading.rubyApply`、`reading.rubyCancel`、`reading.rubyDump`。
    pub fn test_command(self: &Rc<Self>, cmd: &str) -> bool {
        let Some(rest) = cmd.strip_prefix("reading.") else {
            return false;
        };
        if rest.starts_with("ruby") {
            return self.ruby_test(rest);
        }
        let d = self
            .kana
            .borrow()
            .as_ref()
            .map(ComponentHandle::clone_strong);
        let Some(d) = d else {
            println!("測試：沒有開著的輸入整行假名");
            return true;
        };
        if let Some(v) = rest.strip_prefix("kana:") {
            d.set_kana(v.into());
            d.invoke_edited();
        } else {
            match rest {
                "apply" => {
                    d.invoke_apply();
                    println!("測試：輸入整行假名 已套用");
                    return true;
                }
                "cancel" => {
                    d.invoke_cancel();
                    println!("測試：輸入整行假名 已取消");
                    return true;
                }
                "dump" => {}
                _ => {
                    println!("測試：輸入整行假名看不懂 {cmd}");
                    return true;
                }
            }
        }
        println!(
            "測試：輸入整行假名 原文「{}」、假名「{}」、預覽「{}」、套用鈕「{}」（套用：{}）",
            d.get_source(),
            d.get_kana(),
            d.get_preview(),
            d.get_apply_text(),
            d.get_can_apply()
        );
        true
    }

    /// 接上「挑檔」與「讀檔」（主視窗接線時呼叫一次，沒接的話按下去只寫一句）。
    pub fn enable_import(&self, pick: PickFile, read: ReadBytes) {
        *self.import.borrow_mut() = Some((pick, read));
    }

    /// 從全假名文字檔匯入…（一律先預覽）
    pub fn open_import(self: &Rc<Self>) {
        if (self.host.tapping)() {
            self.say(&t("打點模式中無法變更讀音。"));
            return;
        }
        let hooks = self.import.borrow().clone();
        let Some((pick, read)) = hooks else {
            self.say(&t("目前版本無法選擇檔案。"));
            return;
        };
        // 挑完再接著做；取消挑檔：什麼都不做
        let w = Rc::downgrade(self);
        pick(Box::new(move |path| {
            if let (Some(path), Some(me)) = (path, w.upgrade()) {
                me.import_from(&read, &path);
            }
        }));
    }

    /// 匯入的第二步（挑好檔之後）：讀、轉成假名行、預覽。
    fn import_from(self: &Rc<Self>, read: &ReadBytes, path: &std::path::Path) {
        let bytes = match read(path) {
            Ok(b) => b,
            Err(e) => {
                self.say(&e);
                return;
            }
        };
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_string();
        let lines = kana_lines_of(&bytes, &ext);
        if lines.is_empty() {
            self.say(&t("此檔案中沒有可作為假名行的文字。"));
            return;
        }
        let mut out = None;
        (self.host.with_session)(&mut |s: &mut Session| {
            out = Some(match s.kana_import_plan(&lines) {
                Ok(plan) => {
                    let matched = plan.aligned.iter().filter(|x| x.2).count();
                    Ok((
                        rows(s, "lyric.reading.import", &plan),
                        (
                            t("對應 {0} 行（覆寫 {1} 份讀音）；{2} 行假名沒有對應的行，不匯入。")
                                .replace("{0}", &matched.to_string())
                                .replace("{1}", &plan.overwritten.to_string())
                                .replace("{2}", &plan.unmatched.len().to_string()),
                            done_text("lyric.reading.import", &plan),
                            matched,
                        ),
                        plan.lost,
                        plan.revision,
                    ))
                }
                Err(e) => Err(e),
            });
        });
        let (prows, (psummary, done, count), plosses, prev) = match out {
            Some(Ok(x)) => x,
            Some(Err(e)) => {
                self.say(&refusal_text(e));
                return;
            }
            None => return,
        };
        let me = Rc::downgrade(self);
        match crate::studio_impact::open(
            &t("從全假名文字檔匯入"),
            &prows,
            &psummary,
            plosses,
            Some(count),
            move || {
                if let Some(me) = me.upgrade() {
                    me.commit_as("lyric.reading.import", prev, Some(done.clone()));
                }
            },
            |_| {},
        ) {
            Ok(d) => (self.host.keep_impact)(d),
            Err(_) => self.say(&t("無法開啟視窗。")),
        }
    }

    /// 測試用（輸入ルビ）。
    fn ruby_test(self: &Rc<Self>, rest: &str) -> bool {
        let d = self
            .ruby
            .borrow()
            .as_ref()
            .map(ComponentHandle::clone_strong);
        let Some(d) = d else {
            println!("測試：沒有開著的輸入ルビ");
            return true;
        };
        if let Some(v) = rest.strip_prefix("ruby:") {
            d.set_reading(v.into());
            d.invoke_edited();
        } else if let Some(v) = rest.strip_prefix("rubyTime:") {
            let (i, time) = v.split_once(':').unwrap_or((v, ""));
            match i.parse::<i32>() {
                Ok(i) => d.invoke_time_edited(i, time.into()),
                Err(_) => println!("測試：輸入ルビ看不懂 {rest}"),
            }
        } else if let Some(v) = rest.strip_prefix("rubyRange:") {
            let (a, b) = v.split_once(':').unwrap_or((v, v));
            if let (Ok(a), Ok(b)) = (a.parse::<i32>(), b.parse::<i32>()) {
                d.set_from_char(a);
                d.set_to_char(b);
                d.invoke_edited();
            }
        } else {
            match rest {
                "rubyApply" => {
                    d.invoke_apply();
                    println!("測試：輸入ルビ 已套用");
                    return true;
                }
                "rubyCancel" => {
                    d.invoke_cancel();
                    println!("測試：輸入ルビ 已取消");
                    return true;
                }
                "rubyDump" => {}
                _ => {
                    println!("測試：輸入ルビ看不懂 {rest}");
                    return true;
                }
            }
        }
        println!(
            "測試：輸入ルビ 親文字「{}」、範圍 {}–{}／{}、讀音「{}」、{} 格、警示「{}」（套用：{}）",
            d.get_parent_text(),
            d.get_from_char(),
            d.get_to_char(),
            d.get_char_count(),
            d.get_reading(),
            d.get_segs().row_count(),
            d.get_warn(),
            d.get_can_apply()
        );
        true
    }

    fn commit(self: &Rc<Self>, id: &str, revision: u64) {
        self.commit_as(id, revision, None);
    }

    /// 套用；`done`：成功時狀態列寫的字（沒給就寫「〈指令〉：已套用」）。
    fn commit_as(self: &Rc<Self>, id: &str, revision: u64, done: Option<String>) {
        let mut out = None;
        (self.host.with_session)(&mut |s: &mut Session| {
            out = Some(s.reading_commit(revision).map(|_cs| ()));
        });
        match out {
            Some(Ok(())) => {
                (self.host.changed)();
                self.say(&done.unwrap_or_else(|| {
                    crate::tc("TapTablet", "", "{0}：已套用（Ctrl+Z 復原）")
                        .replace("{0}", &title(id))
                }));
            }
            Some(Err(e)) => self.say(&refusal_text(e)),
            None => {}
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// 「輸入ルビ」的時間一個字一個字打：打到一半不當成 0 秒、那一格不重建（焦點不掉）；有一格看不懂時不能套用，
    /// 去改別格也一樣；直接點「套用」寫進打完的時間。
    #[test]
    fn ruby_times_can_be_typed_key_by_key() {
        use i_slint_backend_testing::{AccessibleRole, ElementHandle, ElementQuery};
        use karastella_core::edit::open::{OpenRequest, open_lyrics};
        use karastella_core::edit::selection::{Selection, Station};
        use karastella_core::plugins::host::{Host as Formats, NoCalls};
        use slint::platform::{Key, PointerEventButton, WindowEvent};

        i_slint_backend_testing::init_no_event_loop();
        let bytes = "[00:05.00]<00:05.00>春<00:05.40>の<00:05.70>雨<00:06.10>が<00:06.40>\n@Ruby1=雨,あめり\n";
        let formats = Formats::new(std::iter::empty(), &NoCalls);
        let request = OpenRequest {
            bytes: bytes.into(),
            ext: "lrc".into(),
            ..OpenRequest::default()
        };
        let settings = karastella_core::settings::Settings::default();
        let opened = open_lyrics(&formats, &settings, &request).unwrap();
        let mut s = Session::from_opened(opened, bytes.into());
        let (track, line) = {
            let t = &s.document().tracks[0];
            (t.id, t.lines[0].id)
        };
        s.select(Selection::at(track, line, Station::Unit(2)));
        let s = Rc::new(RefCell::new(s));
        let s2 = s.clone();
        let r = Reading::new(Host {
            with_session: Rc::new(move |f: &mut dyn FnMut(&mut Session)| {
                f(&mut s2.borrow_mut());
                true
            }),
            tapping: Rc::new(|| false),
            changed: Rc::new(|| {}),
            status: Rc::new(|_: &str| {}),
            keep_impact: Rc::new(|_| {}),
        });
        r.open_ruby();
        let dlg = r.dialogs().1.unwrap();
        let w = dlg.window();
        w.set_size(slint::LogicalSize::new(640.0, 560.0));
        w.dispatch_event(WindowEvent::WindowActiveChanged(true));
        let click = |e: &ElementHandle| {
            let (p, s) = (e.absolute_position(), e.size());
            let position = slint::LogicalPosition::new(p.x + s.width / 2.0, p.y + s.height / 2.0);
            let button = PointerEventButton::Left;
            w.dispatch_event(WindowEvent::PointerPressed { position, button });
            slint::platform::update_timers_and_animations();
            w.dispatch_event(WindowEvent::PointerReleased { position, button });
            slint::platform::update_timers_and_animations();
        };
        let press = |text: slint::SharedString| {
            w.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
            w.dispatch_event(WindowEvent::KeyReleased { text });
            slint::platform::update_timers_and_animations();
        };
        let cell = |ch: char| {
            ElementQuery::from_root(&dlg)
                .match_accessible_role(AccessibleRole::TextInput)
                .find_all()
                .into_iter()
                .find(|e| e.accessible_label().is_some_and(|l| l.starts_with(ch)))
                .unwrap()
        };
        // 點那一格、清空、一個字一個字打
        let fill = |ch: char, time: &str| {
            click(&cell(ch));
            press(Key::End.into());
            for _ in 0..12 {
                press(Key::Backspace.into());
            }
            let mut typed = String::new();
            for c in time.chars() {
                typed.push(c);
                press(c.into());
                let shown = cell(ch).accessible_value();
                assert_eq!(shown.as_deref(), Some(typed.as_str()));
            }
        };
        fill('め', "00:05,800");
        assert!(!dlg.get_can_apply(), "「め」看不懂");
        fill('り', "00:05.900");
        assert!(!dlg.get_can_apply(), "「り」對了，「め」還是看不懂");
        assert!(dlg.get_warn().contains('2'), "{}", dlg.get_warn());
        assert_eq!(cell('め').accessible_value().as_deref(), Some("00:05,800"));
        fill('め', "00:05.800");
        assert!(dlg.get_can_apply(), "{}", dlg.get_warn());
        let apply = ElementQuery::from_root(&dlg)
            .match_accessible_role(AccessibleRole::Button)
            .find_all()
            .into_iter()
            .find(|b| b.accessible_label().is_some_and(|l| l.starts_with("套用")))
            .unwrap();
        click(&apply);
        let times = s.borrow().ruby_target().unwrap().times;
        assert_eq!(times, [None, Some(5800), Some(5900)]);
    }

    #[test]
    fn display_commands_map_to_the_three_kinds() {
        assert_eq!(display_of("view.reading.none"), Some(ReadingDisplay::None));
        assert_eq!(display_of("view.reading.ruby"), Some(ReadingDisplay::Ruby));
        assert_eq!(
            display_of("view.reading.twoLine"),
            Some(ReadingDisplay::DualLine)
        );
        assert_eq!(display_of("lyric.reading.kanaTiming"), None);
    }

    #[test]
    fn changing_the_display_works_in_tap_mode_but_editing_does_not() {
        for id in [
            "view.reading.none",
            "view.reading.ruby",
            "view.reading.twoLine",
            "lyric.reading.toggleDisplay",
        ] {
            assert!(
                enabled(id, true, true, true),
                "{id} 不動文件，打點模式中也能用"
            );
            assert!(!enabled(id, false, false, false), "{id} 要有開著的文件");
        }
        for id in [
            "lyric.reading.kanaTiming",
            "lyric.reading.autoAlign",
            "lyric.reading.clearTimes",
            "lyric.reading.twoLine",
            "lyric.reading.ruby",
        ] {
            assert!(enabled(id, true, false, false));
            assert!(!enabled(id, true, true, false), "{id} 打點模式中不能做");
            assert!(
                !enabled(id, true, false, true),
                "{id} 翻譯、羅馬字的行不掛讀音"
            );
        }
    }

    #[test]
    fn preview_without_a_document_says_why_and_cannot_apply() {
        // 試算的形狀：refusal 時 warn 有字、ok 是 false、不會要求預覽
        let pv = KanaPreview {
            units: Vec::new(),
            note: String::new(),
            warn: refusal_text(ReadingRefusal::NoSelection),
            counts: None,
            ok: false,
            revision: 7,
            needs_review: false,
        };
        assert!(!pv.ok && !pv.warn.is_empty() && !pv.needs_review);
        // 正常的那一種：warn 空、ok 真
        let pv = KanaPreview {
            units: vec![("あ".into(), vec!["あ".into()])],
            note: kana_note(0, 1, 2),
            warn: String::new(),
            counts: Some((0, 1, 2)),
            ok: true,
            revision: 8,
            needs_review: true,
        };
        assert!(pv.ok && pv.warn.is_empty());
        assert!(pv.note.contains('1') && pv.note.contains('2'));
        // 影響寫在套用鈕上（Qt 版 apply_label）：沒有影響時就是「套用」
        let label = kana_apply_label(pv.counts);
        assert!(label.contains('1') && label.contains('2') && label != kana_apply_label(None));
        assert_eq!(kana_apply_label(Some((0, 0, 0))), kana_apply_label(None));
        assert_eq!(
            units_text(&[
                ("春".into(), vec!["は".into(), "る".into()]),
                ("の".into(), Vec::new())
            ]),
            "春（は・る）｜の"
        );
    }

    #[test]
    fn kana_note_only_lists_what_actually_happens() {
        assert!(kana_note(0, 0, 0).is_empty(), "都沒有的時候不寫");
        let note = kana_note(3, 2, 5);
        assert!(note.contains('3') && note.contains('2') && note.contains('5'));
        assert!(!kana_note(1, 0, 0).contains('0'), "沒有的那幾項不寫出來");
    }

    #[test]
    fn crossing_keeps_the_text_and_counts() {
        let c = Crossing {
            mode: CrossMode::Split,
            text: "あいう".into(),
            chars: 3,
            times: 2,
            timed: vec![0, 2],
            shared: true,
        };
        // 分割點最多到字數減一（三個字＝最多切在第 2 個字之後）
        assert_eq!(c.chars.saturating_sub(1), 2);
        assert!(c.times > 0, "有逐字時間才有「改成獨立，留著」可選");
        let one = Crossing {
            mode: CrossMode::Split,
            text: "あ".into(),
            chars: 1,
            times: 0,
            timed: Vec::new(),
            shared: true,
        };
        assert_eq!(one.chars.saturating_sub(1), 0, "只有一個字的讀音拆不開");
    }

    #[test]
    fn kana_lines_come_from_the_main_track_of_the_file() {
        // 一份最小的 LRC（中性的假名，不是歌詞）：空行與沒有文字的行不算
        let lrc = "[00:01.00]あいう\n\n[00:02.00]えお\n";
        let lines = kana_lines_of(lrc.as_bytes(), "lrc");
        assert_eq!(lines, vec!["あいう".to_string(), "えお".to_string()]);
        // 看不出格式的位元組：回空的，呼叫端會寫「沒有可以當假名行的文字」
        assert!(kana_lines_of(&[0xff, 0xfe, 0x00], "bin").is_empty());
        assert!(kana_lines_of(b"", "lrc").is_empty());
    }

    #[test]
    fn empty_time_means_the_character_joins_the_previous_one() {
        assert!(
            time_field(None).is_empty(),
            "留空＝併進前一段，不寫「（沒有）」"
        );
        assert_eq!(time_field(Some(61_234)), "01:01.234");
        assert_eq!(time_field(Some(0)), "00:00.000");
    }

    #[test]
    fn some_refusals_still_open_the_dialog_so_you_can_fix_the_kana() {
        assert!(can_open(ReadingRefusal::NotAligned), "對不上時要讓人改字");
        assert!(can_open(ReadingRefusal::Unchanged));
        assert!(!can_open(ReadingRefusal::NoSelection));
        assert!(!can_open(ReadingRefusal::NotReadingTrack));
        assert!(!can_open(ReadingRefusal::ReadOnly));
    }

    #[test]
    fn every_refusal_has_a_sentence() {
        for r in [
            ReadingRefusal::ReadOnly,
            ReadingRefusal::NoSelection,
            ReadingRefusal::NotReadingTrack,
            ReadingRefusal::NoUnaligned,
            ReadingRefusal::NotAligned,
            ReadingRefusal::Unchanged,
            ReadingRefusal::OnlyUnaligned,
            ReadingRefusal::CrossLine,
            ReadingRefusal::HasUnaligned,
            ReadingRefusal::BadRange,
            ReadingRefusal::BadTime,
            ReadingRefusal::BadSplit,
            ReadingRefusal::Stale,
        ] {
            assert!(!refusal_text(r).is_empty(), "{r:?} 要有說法");
        }
    }

    #[test]
    fn titles_differ_per_command() {
        let xs = [
            title("lyric.reading.kanaTiming"),
            title("lyric.reading.autoAlign"),
            title("lyric.reading.clearTimes"),
        ];
        assert!(xs.iter().all(|x| !x.is_empty()));
        assert_eq!(
            xs.iter().collect::<std::collections::HashSet<_>>().len(),
            3,
            "三個指令的標題不一樣"
        );
    }
}
