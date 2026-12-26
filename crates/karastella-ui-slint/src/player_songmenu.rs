//! 播放器選單「歌詞 ▸ 顯示與這首的設定…」：桌面版系統匣選單裡的快速切換（顯示翻譯、讀音顯示、這首的漢字當作、
//! 這首的間奏門檻、樣式包），用同一張選單卡（listops）一層一層選。字與值和系統匣同一組；全部寫進設定資料夾，
//! 浮動歌詞也跟著變。

use std::path::Path;

use karastella_core::sandbox::ConfigDir;
use karastella_core::settings::{Layer, Value, edit::Change, store};

use crate::LyricsView;
use crate::songlyrics::{SONG_CJKS, SONG_GAPS};
use crate::tablet_settings::lookup;

/// 選單卡上的一項。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Item {
    Translation,
    Reading,
    Cjk,
    Gap,
    Skin,
    /// 分隔線
    Line,
}

/// `[overlay] reading_display` 的三個值，照這個順序換（和系統匣的「讀音顯示」同一組）。
const READINGS: [(&str, &str); 3] = [("ruby", "ルビ"), ("dual", "雙行"), ("none", "不顯示")];

fn tr(s: &str, args: &[&str]) -> String {
    crate::tf("Player", s, args)
}

/// 系統匣選單的字（情境 `LyricsMenu`、區分註記＝指令 ID），拿掉助記符。
fn menu(id: &str, text: &str) -> String {
    crate::menu_label(&crate::tc("LyricsMenu", id, text))
}

fn translation_on(layer: &Layer) -> bool {
    !matches!(
        lookup(layer, &["overlay", "translation_visible"]),
        Some(Value::Bool(false))
    )
}

fn reading_now(layer: &Layer) -> usize {
    match lookup(layer, &["overlay", "reading_display"]) {
        Some(Value::Str(s)) => READINGS.iter().position(|r| r.0 == s).unwrap_or(0),
        _ => 0,
    }
}

fn reading_text(i: usize) -> String {
    tr(
        "讀音顯示：{0}",
        &[&crate::tc("LyricsSettings", "", READINGS[i].1)],
    )
}

fn translation_text(on: bool) -> String {
    tr(
        if on {
            "顯示翻譯：開"
        } else {
            "顯示翻譯：關"
        },
        &[],
    )
}

/// 這首（內建的示範沒有音檔，沒得記）。
fn song() -> Option<karastella_core::discovery::Song> {
    super::current_audio().map(|p| karastella_core::discovery::Song {
        path: Some(p.to_string_lossy().into_owned()),
        ..karastella_core::discovery::Song::default()
    })
}

/// 漢字當作、間奏門檻各個選項的字。
fn cjk_labels() -> Vec<String> {
    SONG_CJKS
        .iter()
        .map(|(tail, _, text)| menu(&format!("lyrics.cjk.{tail}"), text))
        .collect()
}

fn gap_labels() -> Vec<String> {
    SONG_GAPS
        .iter()
        .map(|(tail, _, text)| menu(&format!("lyrics.gap.{tail}"), text))
        .collect()
}

/// 這首現在選的是第幾個（漢字當作, 間奏門檻）。
fn song_now(dir: &Path) -> (usize, usize) {
    let cd = ConfigDir::open(dir, false).ok();
    let (cjk, gap) = song().map_or(("auto".to_string(), None), |s| {
        crate::songlyrics::song_prefs(cd.as_ref(), &s)
    });
    (
        SONG_CJKS.iter().position(|x| x.1 == cjk).unwrap_or(0),
        SONG_GAPS.iter().position(|x| x.1 == gap).unwrap_or(0),
    )
}

fn skin_now(layer: &Layer) -> String {
    match lookup(layer, &["overlay", "skin"]) {
        Some(Value::Str(s)) => s,
        _ => String::new(),
    }
}

/// 樣式包的名稱；沒有用時只寫「不使用」（設定頁的整句在選單卡上放不下）。
fn skin_short(id: &str) -> String {
    if id.is_empty() {
        crate::tc("Player", "", "不使用")
    } else {
        crate::settings_ui::skin_label(id).to_string()
    }
}

/// 第一層：每一項寫著現在的值。
pub(super) fn open(u: &LyricsView, dir: &Path) {
    let layer = super::load_layer(dir);
    let mut items = vec![Item::Translation, Item::Reading];
    if song().is_some() {
        items.extend([Item::Line, Item::Cjk, Item::Gap]);
    }
    items.extend([Item::Line, Item::Skin]);
    let (cjk, gap) = song_now(dir);
    let names: Vec<String> = items
        .iter()
        .map(|i| match i {
            Item::Translation => translation_text(translation_on(&layer)),
            Item::Reading => reading_text(reading_now(&layer)),
            Item::Cjk => tr("這首的漢字當作：{0}", &[&cjk_labels()[cjk]]),
            Item::Gap => tr("這首的間奏門檻：{0}", &[&gap_labels()[gap]]),
            Item::Skin => tr("樣式包：{0}", &[&skin_short(&skin_now(&layer))]),
            Item::Line => "—".into(),
        })
        .collect();
    super::listops::open_sheet(
        u,
        super::listops::Sheet::Display(items),
        &tr("顯示與這首的設定", &[]),
        &names,
    );
}

/// 第一層選了一項：能直接換的就換，其他開下一層。
pub(super) fn picked(u: &LyricsView, dir: &Path, item: Item) {
    use super::listops::{Sheet, open_sheet};
    let layer = super::load_layer(dir);
    let (cjk, gap) = song_now(dir);
    match item {
        Item::Line => {}
        Item::Translation => {
            let on = !translation_on(&layer);
            let c = Change::set(&["overlay", "translation_visible"], Value::Bool(on));
            save(u, dir, c, &translation_text(on));
        }
        Item::Reading => {
            let next = (reading_now(&layer) + 1) % READINGS.len();
            let c = Change::set(
                &["overlay", "reading_display"],
                Value::Str(READINGS[next].0.into()),
            );
            save(u, dir, c, &reading_text(next));
        }
        Item::Cjk => {
            let l = cjk_labels();
            open_sheet(
                u,
                Sheet::SongCjk,
                &tr("這首的漢字當作：{0}", &[&l[cjk]]),
                &l,
            );
        }
        Item::Gap => {
            let l = gap_labels();
            open_sheet(
                u,
                Sheet::SongGap,
                &tr("這首的間奏門檻：{0}", &[&l[gap]]),
                &l,
            );
        }
        Item::Skin => {
            let ids = crate::settings_ui::skin_ids(&layer);
            let names: Vec<String> = ids
                .iter()
                .map(|i| crate::settings_ui::skin_label(i).to_string())
                .collect();
            let now = skin_short(&skin_now(&layer));
            open_sheet(u, Sheet::Skin(ids), &tr("樣式包：{0}", &[&now]), &names);
        }
    }
}

/// 選了一個樣式包（和系統匣的「樣式包 ▸」一樣，馬上存）。
pub(super) fn pick_skin(u: &LyricsView, dir: &Path, id: &str) {
    let c = if id.is_empty() {
        Change::reset(&["overlay", "skin"])
    } else {
        Change::set(&["overlay", "skin"], Value::Str(id.into()))
    };
    let name = skin_short(id);
    save(u, dir, c, &tr("樣式包：{0}", &[&name]));
}

/// 這首的漢字當作、間奏門檻：依音檔記住，照新的把這首重讀一次（位置與播放狀態不變）。
pub(super) fn pick_song(u: &LyricsView, dir: &Path, cjk: Option<usize>, gap: Option<usize>) {
    let cjk = cjk.and_then(|i| SONG_CJKS.get(i));
    let gap = gap.and_then(|i| SONG_GAPS.get(i));
    let ok = song()
        .zip(ConfigDir::open(dir, false).ok())
        .is_some_and(|(s, cd)| {
            crate::songlyrics::write_song_prefs(&cd, &s, cjk.map(|x| x.1), gap.map(|x| x.1))
        });
    if ok {
        crate::android::rebuild();
    } else {
        fail(u);
    }
}

fn save(u: &LyricsView, dir: &Path, change: Change, done: &str) {
    let ok = ConfigDir::open(dir, false).is_ok_and(|cd| store::save(&cd, &[change]).is_ok());
    if ok {
        crate::settings_ui::host::set_draft(None);
        super::set_status(u, done);
    } else {
        fail(u);
    }
}

fn fail(u: &LyricsView) {
    super::set_status(u, &tr("無法寫入設定檔。", &[]));
}
