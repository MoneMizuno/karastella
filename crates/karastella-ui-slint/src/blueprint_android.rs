//! 平板的藍圖樣稿的假資料（docs/design/tablet-adaptation.md、player.md、quick-tap.md）：
//! 只給 `cargo xtask ui-shots` 畫圖用，不接任何邏輯。曲名、句子都是合成的樣本（不是歌詞）。

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::rc::Rc;

/// 一張樣稿：檔名、說明、大小、底色，和叫出／收起它的動作。
/// 元件在 `show` 時才建立、`hide` 時丟掉：截圖平台抓的是最後建立的那個視窗，一次只能有一個。
pub struct Shot {
    pub name: &'static str,
    pub caption: String,
    pub w: u32,
    pub h: u32,
    pub bg: [u8; 3],
    pub show: Box<dyn Fn()>,
    pub hide: Box<dyn Fn()>,
    /// 電視的樣稿（design/player §6）：畫面本身畫成這個大小，四周留邊（`bg` 色）放進 `w`×`h` 的中間
    pub inner: Option<(u32, u32)>,
}

fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}

fn shot<C: ComponentHandle + 'static>(
    name: &'static str,
    caption: &str,
    (w, h): (u32, u32),
    bg: [u8; 3],
    make: impl Fn() -> Option<C> + 'static,
) -> Shot {
    let live: Rc<RefCell<Option<C>>> = Rc::default();
    let shown = live.clone();
    Shot {
        name,
        caption: caption.to_string(),
        w,
        h,
        bg,
        show: Box::new(move || {
            let c = make();
            if let Some(c) = &c {
                let _ = c.show();
            }
            *shown.borrow_mut() = c;
        }),
        hide: Box::new(move || {
            if let Some(c) = live.borrow_mut().take() {
                let _ = c.hide();
            }
        }),
        inner: None,
    }
}

fn lyrics() -> ModelRc<crate::TLyric> {
    let l = |ruby: &str, text: &str, singer: &str, current: bool| crate::TLyric {
        ruby: ruby.into(),
        text: text.into(),
        sung: 0.0,
        singer: singer.into(),
        current,
    };
    model(vec![
        l("", "遠くで鐘が鳴っていた", "", false),
        l(
            "はる　　あめ　　まち　　ぬ",
            "春の雨が街を濡らす",
            "A",
            true,
        ),
        l("しろ　かさ　はな　さ", "白い傘の花が咲く", "B", false),
    ])
}

fn songs(folders: bool) -> ModelRc<crate::TSong> {
    let names = [
        ("樣本曲 A", "樣本演唱者", "4:00", 0),
        ("樣本曲 B", "樣本演唱者", "3:42", 0),
        ("樣本曲 C", "樣本演唱者 feat. 合唱", "4:15", 0),
        ("樣本曲 D", "另一位演唱者", "3:58", 1),
        ("樣本曲 E", "另一位演唱者", "5:02", 2),
        ("樣本曲 F（Remix）", "樣本演唱者", "3:20", 3),
        ("樣本曲 G", "樣本演唱者", "4:41", 0),
        ("樣本曲 H", "樣本合唱團", "", 4),
    ];
    model(
        names
            .iter()
            .enumerate()
            .map(|(i, (n, sub, len, state))| crate::TSong {
                name: format!("{:02} {n}", i + 1).into(),
                sub: if folders {
                    format!(
                        "{sub}・{}",
                        if *state == 4 {
                            "只有歌詞，沒有音檔"
                        } else {
                            "1 首"
                        }
                    )
                } else {
                    (*sub).to_string()
                }
                .into(),
                length: (*len).into(),
                state: *state,
                playing: i == 0 && !folders,
                folder: folders && *state != 4,
            })
            .collect(),
    )
}

fn stations() -> ModelRc<crate::TStation> {
    let st = |ruby: &str, text: &str, time: &str, stamped: bool, cursor: bool| crate::TStation {
        ruby: ruby.into(),
        text: text.into(),
        time: time.into(),
        stamped,
        cursor,
    };
    model(vec![
        st("はる", "春", "0:41.20", true, false),
        st("", "の", "0:41.62", true, false),
        st("あめ", "雨", "—", false, true),
        st("", "が", "—", false, false),
        st("まち", "街", "—", false, false),
        st("", "を", "—", false, false),
        st("ぬ", "濡", "—", false, false),
        st("", "らす", "—", false, false),
    ])
}

/// 所有平板樣稿。
#[must_use]
pub fn shots() -> Vec<Shot> {
    let light = [0xf3, 0xf3, 0xf3];
    let dark = [0x10, 0x14, 0x18];
    let mut v = Vec::new();
    // Studio：不另畫，就是 PC 的同一個畫面放在平板大小（tablet-adaptation §2；設定在 shots.rs 的 settings-zh-1280x800）
    for (name, cap, size) in [
        (
            "bp-tab-studio-land",
            "Studio 主視窗原封不動放在平板橫放 1280×800（PC 同一份）",
            (1280, 800),
        ),
        (
            "bp-tab-studio-port",
            "Studio 主視窗原封不動放在平板直放 800×1280（看哪裡要照 §3 收）",
            (800, 1280),
        ),
    ] {
        v.push(shot(name, cap, size, light, move || {
            crate::blueprint::studio_main("zh", false, false, size)
        }));
    }
    for (name, cap, portrait, size) in [
        (
            "bp-player-tab-land",
            "播放器（Android 唯一自有的畫面）：歌詞＋控制列＋播放清單（橫放）",
            false,
            (1280, 800),
        ),
        (
            "bp-player-tab-port",
            "播放器直放（播放清單收起）",
            true,
            (800, 1280),
        ),
    ] {
        v.push(shot(name, cap, size, dark, move || {
            let c = crate::BpTabLyrics::new().ok()?;
            c.set_w(size.0 as f32);
            c.set_h(size.1 as f32);
            c.set_portrait(portrait);
            c.set_lines(lyrics());
            c.set_queue(songs(false));
            Some(c)
        }));
    }
    v.push(shot(
        "bp-player-browse",
        "選歌：資料夾瀏覽＋每首的歌詞狀態",
        (1280, 800),
        light,
        || {
            let c = crate::BpSongBrowser::new().ok()?;
            c.set_songs(songs(true));
            Some(c)
        },
    ));
    // 編輯器的觸控操作（tablet-adaptation §2、§4）：打點鈕的兩種擺法（橫放、直放、電腦版）、四種狀態、選範圍、時間軸手勢
    for (name, cap, plan, touch, size) in [
        (
            "bp-stamp-a-land",
            "打點鈕甲：傳輸列右側一顆大按鈕（平板橫放）",
            1,
            true,
            (1280, 800),
        ),
        (
            "bp-stamp-a-port",
            "打點鈕甲：平板直放，其他按鈕收進「⋮」",
            1,
            true,
            (800, 1280),
        ),
        ("bp-stamp-a-pc", "打點鈕甲：電腦版", 1, false, (1440, 900)),
        (
            "bp-stamp-b-land",
            "打點鈕乙：狀態列上面左右兩塊打點區（平板橫放）",
            2,
            true,
            (1280, 800),
        ),
        (
            "bp-stamp-b-port",
            "打點鈕乙：平板直放",
            2,
            true,
            (800, 1280),
        ),
        (
            "bp-stamp-b-pc",
            "打點鈕乙：電腦版（預設不出現，從「檢視 ▸ 面板」打開時）",
            2,
            false,
            (1440, 900),
        ),
    ] {
        v.push(shot(name, cap, size, light, move || {
            let c = crate::BpStampStudio::new().ok()?;
            c.set_w(size.0 as f32);
            c.set_h(size.1 as f32);
            c.set_plan(plan);
            c.set_touch(touch);
            c.set_portrait(size.1 > size.0);
            Some(c)
        }));
    }
    v.push(shot(
        "bp-stamp-states",
        "打點鈕的四種狀態：沒開、可以打、按下、不能打",
        (1280, 460),
        light,
        || crate::BpStampStates::new().ok(),
    ));
    v.push(shot(
        "bp-touch-select",
        "歌詞表用手指選一段範圍：長按選起點、點終點",
        (1280, 800),
        light,
        || crate::BpTouchSelect::new().ok(),
    ));
    v.push(shot(
        "bp-touch-timeline",
        "時間軸的手勢：單指捲動、在方塊上選範圍、兩指縮放",
        (1280, 800),
        light,
        || crate::BpTouchTimeline::new().ok(),
    ));
    // android-flows §4（Android 平板回報）：選歌的來源與儲存位置、授權說明卡（要求前／拒絕過兩次後）
    v.push(shot(
        "bp-aflow-sources",
        "選歌：來源（媒體庫、儲存位置、加入的資料夾）與點得到的麵包屑",
        (1280, 800),
        light,
        || {
            let c = crate::BpSourceBrowser::new().ok()?;
            c.set_songs(songs(true));
            Some(c)
        },
    ));
    for (name, cap, denied) in [
        ("bp-aflow-permission", "授權說明卡：要權限之前先說明", false),
        (
            "bp-aflow-permission-denied",
            "授權說明卡：拒絕過兩次之後",
            true,
        ),
    ] {
        v.push(shot(name, cap, (1280, 800), light, move || {
            let c = crate::BpPermissionCard::new().ok()?;
            c.set_denied(denied);
            Some(c)
        }));
    }
    // tablet-adaptation §9 A-3b：畫面上的訊息框（Android 原本只跳 Toast、一律當「取消」）。
    // 按鈕由左到右；primary＝主要動作（最右，手機直向時最上）；danger＝破壞性（取代、刪除）
    // 句子照 i18n-terms §5 的書面語
    let unsaved = "「demo.ktnproj」已經變更。\n\n要儲存變更嗎？";
    let long = "這個樣本的內文刻意寫得很長，用以檢視內文超出畫面時的樣子：內文區塊自行捲動，標題列與按鈕列維持可見。\n\n".repeat(12);
    for (name, cap, size, kind, title, body, buttons, primary, danger) in [
        ("bp-amsg-unsaved", "訊息框：未儲存的變更（儲存／不儲存／取消，照 dialogs §2）", (1280, 800), 1, "未儲存的變更", unsaved.to_string(), vec!["取消", "不儲存", "儲存"], 2, false),
        ("bp-amsg-replace", "訊息框：檔案已存在（破壞性：取代用警告色）", (1280, 800), 1, "匯出歌詞", "「song.lrc」已經存在（修改日期：2000-01-01 00:00）。\n\n要取代現有的檔案嗎？取代後，原有的內容將無法復原。".to_string(), vec!["取消", "取代"], 1, true),
        ("bp-amsg-error", "訊息框：錯誤（只有「確定」）", (1280, 800), 2, "無法開啟檔案", "無法讀取「song.lrc」。檔案不存在，或您沒有讀取這個檔案的權限。".to_string(), vec!["確定"], 0, false),
        ("bp-amsg-long", "訊息框：內文很長（內文自己捲，按鈕列看得到）", (1280, 800), 3, "說明", long.clone(), vec!["確定"], 0, false),
        ("bp-amsg-phone", "訊息框：手機直向（按鈕直向疊，主要動作在最上）", (412, 915), 1, "未儲存的變更", unsaved.to_string(), vec!["取消", "不儲存", "儲存"], 2, false),
    ] {
        v.push(shot(name, cap, size, light, move || {
            let c = crate::BpMessage::new().ok()?;
            c.set_w(size.0 as f32);
            c.set_h(size.1 as f32);
            c.set_kind(kind);
            c.set_heading(title.into());
            c.set_body(body.as_str().into());
            c.set_buttons(model(buttons.iter().map(|b| SharedString::from(*b)).collect()));
            c.set_primary(primary);
            c.set_danger(danger);
            Some(c)
        }));
    }
    for (name, cap, hints, size) in [
        (
            "bp-qtap-tab-land",
            "快速打點（PC 與平板共用的元件；平板橫放）",
            false,
            (1280, 800),
        ),
        (
            "bp-qtap-tab-port",
            "快速打點（平板直放）",
            false,
            (800, 1280),
        ),
        (
            "bp-qtap-handheld",
            "快速打點（掌機 1920×1080，顯示手把按鍵）",
            true,
            (1920, 1080),
        ),
    ] {
        v.push(shot(name, cap, size, light, move || {
            let c = crate::BpQuickTap::new().ok()?;
            c.set_w(size.0 as f32);
            c.set_h(size.1 as f32);
            c.set_pad_hints(hints);
            c.set_current(stations());
            c.set_prev_line("遠くで鐘が鳴っていた　0:38.10".into());
            c.set_next_line("白い傘の花が咲く".into());
            c.set_next2_line("風が窓をたたいて".into());
            Some(c)
        }));
    }
    // 電視遙控器與鍵盤（design/player §6）：電視 960×540 dp，四周留邊（左右 48、上下 27 dp，虛線是留邊的界線）。
    // 焦點框是播放器自己畫的（和藍圖 bp-tv-* 並排）
    for (name, cap, mode, block, i) in [
        (
            "tv-player-play",
            "做完：電視，一開始焦點在播放／暫停",
            0,
            3,
            2,
        ),
        (
            "tv-player-list",
            "做完：電視，按右進到清單（焦點在第 3 列）",
            1,
            6,
            2,
        ),
        (
            "tv-player-seek",
            "做完：電視，焦點在進度條（左右＝倒退／前進 5 秒）",
            2,
            2,
            0,
        ),
        (
            "tv-browse",
            "做完：電視，選歌（焦點在第 3 列；確定＝選它、是歌就播）",
            3,
            10,
            2,
        ),
        (
            "tv-menu",
            "做完：電視，長按確定的選單卡（焦點在第一項）",
            4,
            12,
            0,
        ),
    ] {
        let mut s = shot(name, cap, (960, 540), dark, move || {
            let ui = player_real(5_000, mode == 3)?;
            let g = ui.global::<crate::Player>();
            if mode == 4 {
                g.set_sheet_title("03 樣本曲 C".into());
                g.set_sheet(model(
                    ["下一首播放", "加到清單…", "從這個清單移除", "—", "歌曲資訊"]
                        .iter()
                        .map(|t| slint::SharedString::from(*t))
                        .collect(),
                ));
                g.set_sheet_x(300.0);
                g.set_sheet_y(120.0);
                g.set_sheet_open(true);
            }
            // 先顯示、再移焦點（和實際按方向鍵一樣，清單才會跟著捲）
            let _ = ui.show();
            slint::platform::update_timers_and_animations();
            g.set_keys_shown(true);
            g.set_focus_block(block);
            g.set_focus_i(i);
            slint::platform::update_timers_and_animations();
            Some(ui)
        });
        s.inner = Some((864, 486));
        v.push(s);
    }
    // 對照：平板用手指點過之後不畫焦點框（§6.1）
    v.push(shot(
        "bp-tab-touch",
        "對照：平板橫放，用手指點過之後不畫焦點框（按了方向鍵或 Tab 才畫）",
        (1280, 800),
        dark,
        || player_real(5_000, false),
    ));
    // 播放器的實際畫面（做完和樣稿並排）
    v.extend(real_shots());
    v
}

/// 播放器實際畫面用的合成歌詞（不是歌詞；和樣稿同一組句子）。
const PLAYER_SAMPLE: &str = "[00:01.00]<00:01.00>遠<00:01.30>く<00:01.50>で<00:01.70>鐘<00:02.00>が<00:02.20>鳴<00:02.50>っ<00:02.70>て<00:02.90>い<00:03.10>た<00:03.40>\n\
[00:03.60]<00:03.60>春<00:04.00>の<00:04.30>雨<00:04.70>が<00:05.00>街<00:05.50>を<00:05.80>濡<00:06.20>ら<00:06.50>す<00:06.90>\n\
[00:07.10]<00:07.10>白<00:07.40>い<00:07.60>傘<00:08.00>の<00:08.20>花<00:08.60>が<00:08.80>咲<00:09.20>く<00:09.60>\n\
@Ruby1=春,はる\n@Ruby2=雨,あめ\n@Ruby3=街,まち\n@Ruby4=濡,ぬ\n@Ruby5=白,しろ\n@Ruby6=傘,かさ\n@Ruby7=花,はな\n@Ruby8=咲,さ\n";

/// 對照：同一句、整句一個單位（行尾給時間）。
const LATIN_WHOLE: &str = "[00:01.00]<00:01.00>Beautiful day, wonderful night<00:04.40>\n";

/// 英文單字被時間標籤切開的樣本（合成的句子）：「Beau·ti·ful」「won·der·ful」一個字切成幾段，字和字之間有空格。
const LATIN_SAMPLE: &str = "[00:01.00]<00:01.00>Beau<00:01.40>ti<00:01.70>ful <00:02.10>day,<00:02.60> <00:02.80>won<00:03.10>der<00:03.40>ful <00:03.80>night<00:04.40>\n";

fn psongs(browse: bool) -> ModelRc<crate::PSong> {
    let rows = [
        ("01 樣本曲 A", "樣本演唱者", "4:00", 0),
        ("02 樣本曲 B", "樣本演唱者", "3:42", 0),
        ("03 樣本曲 C", "樣本演唱者 feat. 合唱", "4:15", 0),
        ("04 樣本曲 D", "另一位演唱者", "3:58", 1),
        ("05 樣本曲 E", "另一位演唱者", "5:02", 2),
        ("06 樣本曲 F（Remix）", "樣本演唱者", "3:20", 3),
        ("07 樣本曲 G", "樣本演唱者", "4:41", 5),
        ("08 樣本曲 H", "樣本合唱團", "", 4),
    ];
    model(
        rows.iter()
            .enumerate()
            .map(|(i, (n, sub, len, st))| crate::PSong {
                name: (*n).into(),
                sub: if browse && i == 1 {
                    "3 首".into()
                } else {
                    (*sub).into()
                },
                length: if browse && i == 1 {
                    "".into()
                } else {
                    (*len).into()
                },
                state: *st,
                playing: !browse && i == 0,
                folder: browse && i == 1,
                missing: false,
                loading: false,
            })
            .collect(),
    )
}

/// 播放器的實際畫面（真的 LyricsView＋ui/player.slint；觸控尺寸）：`at_ms` 時的歌詞、`browse`＝選歌頁開著。
/// 電視寬度的「字型與語系」頁（和設定視窗同一份內容；`lang` 只在畫這張圖時換）。
fn tv_font_page(name: &'static str, lang: &'static str) -> Shot {
    let live: Rc<RefCell<Option<crate::settings_ui::SettingsUi>>> = Rc::default();
    let shown = live.clone();
    let pick = |lang: &str| {
        let mut l = karastella_core::settings::Layer::default();
        l.values.insert(
            vec!["general".into(), "ui_language".into()],
            karastella_core::settings::Value::Str(lang.into()),
        );
        crate::select_language(Some(&l));
    };
    Shot {
        name,
        caption: format!("設定頁在電視的寬度：字型與語系（{lang}）"),
        w: 864,
        h: 640,
        bg: [0x1c, 0x1c, 0x1c],
        show: Box::new(move || {
            crate::settings_ui::set_compact(true);
            pick(lang);
            let dir = std::path::Path::new("target/tmp/settings-tv").to_path_buf();
            if let Ok(ui) = crate::settings_ui::SettingsUi::open(dir) {
                ui.show_page(1);
                let _ = ui.window().show();
                *shown.borrow_mut() = Some(ui);
            }
        }),
        hide: Box::new(move || {
            if let Some(ui) = live.borrow_mut().take() {
                let _ = ui.window().hide();
            }
            crate::settings_ui::set_compact(false);
            pick("zh-Hant-TW");
        }),
        inner: None,
    }
}

fn player_real(at_ms: i64, browse: bool) -> Option<crate::LyricsView> {
    use karastella_core::display::{Display, Options};
    use karastella_core::formats::{FormatId, read::ReadOptions, read_as};
    use karastella_view::present::Host;
    let read = read_as(
        FormatId::A2,
        PLAYER_SAMPLE.as_bytes(),
        &ReadOptions::default(),
    )?
    .ok()?;
    let display = Display::build(
        &read.document,
        &Options {
            reading: karastella_core::project::ReadingDisplay::Ruby,
            ..Options::default()
        },
    );
    let ui = crate::LyricsView::new().ok()?;
    ui.global::<crate::Kit>().set_touch(true);
    let g = ui.global::<crate::Player>();
    g.set_on(true);
    g.set_title("01 樣本曲 A".into());
    g.set_sync(0);
    g.set_lyric_from("音檔旁 01 樣本曲 A.lrc".into());
    g.set_position("0:05".into());
    g.set_length("4:00".into());
    g.set_progress(0.18);
    g.set_playing(true);
    g.set_repeat(2);
    g.set_queue(psongs(false));
    g.set_queue_source("來源：Music".into());
    if browse {
        g.set_browse_open(true);
        g.set_browse_path("Music › 歌曲".into());
        // 來源一列與麵包屑（android-flows §4.1；名稱是樣本，實機照系統的說法）。新版播放器才有來源一列
        g.set_next_ready(true);
        g.set_sources(ModelRc::new(VecModel::from(
            [
                ("媒體庫", "系統索引的音樂"),
                ("內部共用儲存空間", "音樂與歌詞檔"),
                ("SD 卡", "音樂與歌詞檔"),
                ("Anime Songs", "您加入的資料夾"),
                ("App 資料夾", "由選檔畫面加入"),
                ("我的清單", "已儲存的清單"),
                ("＋ 加入資料夾…", ""),
            ]
            .map(|(n, s)| crate::PSource {
                name: n.into(),
                sub: s.into(),
                add: n.starts_with('＋'),
            })
            .to_vec(),
        )));
        g.set_source_current(1);
        g.set_crumbs(ModelRc::new(VecModel::from(
            ["內部共用儲存空間", "Music", "歌曲"]
                .map(SharedString::from)
                .to_vec(),
        )));
        g.set_browse_can_up(true);
        g.set_browse(psongs(true));
        g.set_browse_selected(0);
        g.set_selected_title("01 樣本曲 A.flac".into());
        g.set_selected_sub("歌詞：音檔旁 01 樣本曲 A.lrc".into());
    }
    let timing = Rc::new(std::cell::Cell::new(crate::Timing::default()));
    let mut host = crate::SlintHost::new(&ui, timing.clone());
    host.restyle(crate::look_for(None));
    let t2 = timing.clone();
    ui.on_lyric_time(move |_| t2.get().at(0.0) as f32);
    host.show(display.scene_at(at_ms), at_ms, false, 1.0, 0.0);
    ui.set_stamp(ui.get_stamp() + 1);
    Some(ui)
}

/// 歌曲資訊的樣本（合成的曲目與檔案，不是真的歌）：照程度挑欄位，沒有值的欄位不列（design/player §5.5 E）。
fn info_rows(level: i32) -> Vec<crate::PInfoRow> {
    let sec = |t: &str| crate::PInfoRow {
        section: t.into(),
        label: "".into(),
        value: "".into(),
    };
    let kv = |k: &str, v: &str| crate::PInfoRow {
        section: "".into(),
        label: k.into(),
        value: v.into(),
    };
    if level == 3 {
        // 自訂：自己挑的幾個（順序也是自己排的）
        return vec![
            kv("曲名", "樣本曲 A"),
            kv("演出者", "樣本演唱者 feat. 範例歌手"),
            kv("作曲", "某作曲人"),
            kv("歌詞", "逐字・音檔旁（有ルビ、翻譯）"),
            kv("格式", "FLAC・24 bit・48 kHz"),
        ];
    }
    let mut v = vec![
        sec("曲目"),
        kv("曲名", "樣本曲 A"),
        kv("演出者", "樣本演唱者 feat. 範例歌手"),
    ];
    // 專輯演出者和演出者不同：兩個都列（相同只列一個）
    v.push(kv("專輯演出者", "樣本演唱者"));
    v.push(kv("專輯", "樣本專輯"));
    if level == 0 {
        return v;
    }
    v.extend([
        kv("作詞", "某作詞人"),
        kv("作曲", "某作曲人"),
        kv("編曲", "某編曲人、另一位編曲人"),
        kv("年份", "2024"),
        kv("曲目", "1／12（光碟 1／1）"),
        kv("類型", "J-Pop"),
        kv("長度", "4:00"),
        sec("歌詞"),
        kv("同步", "逐字"),
        kv("來源", "音檔旁"),
        kv("內容", "有ルビ、有翻譯"),
    ]);
    if level == 1 {
        return v;
    }
    v.extend([
        kv("歌詞檔", "01 樣本曲 A.lrc（A2 逐字＋@Ruby）"),
        sec("檔案"),
        kv("格式", "FLAC（無損）"),
        kv("位元速率", "1,214 kbps（平均）"),
        kv("取樣率", "48 kHz"),
        kv("位元深度", "24 bit"),
        kv("聲道", "2（立體聲）"),
        kv("ReplayGain", "曲目 −7.21 dB・專輯 −6.85 dB"),
        kv("標籤", "Vorbis 註解"),
        kv("大小", "34.7 MB"),
        kv("路徑", "/storage/emulated/0/Music/歌曲/01 樣本曲 A.flac"),
        kv("修改時間", "2000-01-01 00:00"),
        sec("其他標籤"),
        kv("出版", "樣本唱片"),
        kv("ISRC", "XX-A00-24-00001"),
        kv("BPM", "128"),
    ]);
    v
}

/// 播放器實際畫面的出圖（和 bp-player-* 樣稿並排）。
#[must_use]
pub fn real_shots() -> Vec<Shot> {
    let dark = [0x10, 0x14, 0x18];
    let light = [0xf3, 0xf3, 0xf3];
    let mut v = Vec::new();
    for (name, cap, size, browse, bg) in [
        (
            "player-tab-land",
            "播放器實際畫面（橫放 1280×800）",
            (1280, 800),
            false,
            dark,
        ),
        (
            "player-tab-port",
            "播放器實際畫面（直放 800×1280，清單收起）",
            (800, 1280),
            false,
            dark,
        ),
        (
            "player-browse",
            "播放器實際畫面：選歌",
            (1280, 800),
            true,
            light,
        ),
    ] {
        v.push(shot(name, cap, size, bg, move || {
            player_real(5_000, browse)
        }));
    }
    // 設定頁在電視的寬度（960 去掉留邊）：「字型與語系」的一列放不下好幾個欄位，各排一列
    for (name, lang) in [
        ("settings-tv-font-zh", "zh-Hant-TW"),
        ("settings-tv-font-ja", "ja"),
        ("settings-tv-font-en", "en"),
        ("settings-tv-font-ko", "ko"),
    ] {
        v.push(tv_font_page(name, lang));
    }
    // 授權說明卡（android-flows §4.2；藍圖 bp-aflow-permission*）：選歌畫面上，說明與拒絕過兩次之後
    for (name, cap, denied, kind) in [
        ("player-permission", "播放器實際畫面：授權說明卡", false, 0),
        (
            "player-permission-denied",
            "播放器實際畫面：授權說明卡（拒絕過兩次之後）",
            true,
            0,
        ),
        (
            "player-permission-floating",
            "播放器實際畫面：授權說明卡（浮動歌詞）",
            false,
            1,
        ),
    ] {
        v.push(shot(name, cap, (1280, 800), light, move || {
            let ui = player_real(5_000, true)?;
            let g = ui.global::<crate::Player>();
            g.set_perm_open(true);
            g.set_perm_denied(denied);
            g.set_perm_kind(kind);
            Some(ui)
        }));
    }
    // App 內建歌詞的時間微調列（完成後和藍圖 s66d-nudge-app 對照）：微調列＋提示、打開「⋯」
    for (name, cap, menu) in [
        (
            "player-nudge",
            "播放器實際畫面：時間微調列（按了 ＋50 之後的提示）",
            false,
        ),
        (
            "player-nudge-menu",
            "播放器實際畫面：時間微調列的「⋯」",
            true,
        ),
    ] {
        v.push(shot(name, cap, (1280, 800), dark, move || {
            let ui = player_real(5_000, false)?;
            ui.global::<crate::Player>().set_nudge_open(true);
            let mut nd = crate::nudge::Nudge::default();
            if menu {
                ui.set_app_nudge_menu(true);
            } else {
                nd.toast(crate::nudge::changed_text(120, 0), 0.0);
            }
            nd.show(&ui, 120, menu, 0.0);
            Some(ui)
        }));
    }
    // 英文單字被時間標籤切開（字重疊、多出空格的重現用）：浮動歌詞、預設字型風格，
    // 三個時間點（掃到一半、掃完）各一張
    for (name, at, sample) in [
        ("latin-split-mid", 2_000_i64, LATIN_SAMPLE),
        ("latin-split-done", 9_000_i64, LATIN_SAMPLE),
        // 對照：同一句不切（整句一個單位），Slint 自己排的字間
        ("latin-whole", 9_000_i64, LATIN_WHOLE),
    ] {
        v.push(shot(
            name,
            "英文單字被時間標籤切開：同一個字的幾段要接在一起、不重疊、不多空格；字和字之間照原文的空格",
            (1000, 220),
            [0x30, 0x30, 0x38],
            move || {
                use karastella_core::display::{Display, Options};
                use karastella_core::formats::{FormatId, read::ReadOptions, read_as};
                use karastella_view::present::Host;
                let read = read_as(FormatId::A2, sample.as_bytes(), &ReadOptions::default())?
                    .ok()?;
                let display = Display::build(&read.document, &Options::default());
                let ui = crate::LyricsView::new().ok()?;
                ui.global::<crate::Kit>().set_touch(true);
                ui.set_overlay(true);
                let timing = Rc::new(std::cell::Cell::new(crate::Timing::default()));
                let mut host = crate::SlintHost::new(&ui, timing.clone());
                host.restyle(crate::look_for(None));
                let t2 = timing.clone();
                ui.on_lyric_time(move |_| t2.get().at(0.0) as f32);
                host.show(display.scene_at(at), at, false, 1.0, 0.0);
                ui.set_stamp(ui.get_stamp() + 1);
                Some(ui)
            },
        ));
    }
    // 浮動歌詞的互動模式（design/player §5.4 D；藍圖）：看得見的左右把手、觸控感應區 24 px
    v.push(shot(
        "bp-overlay-resize",
        "浮動歌詞的互動模式：左右兩邊的把手拖了改寬度（高度照內容），中間拖了移動",
        (900, 260),
        [0x6a, 0x5a, 0x80],
        || {
            use karastella_core::display::{Display, Options};
            use karastella_core::formats::{FormatId, read::ReadOptions, read_as};
            use karastella_view::present::Host;
            let read = read_as(
                FormatId::A2,
                PLAYER_SAMPLE.as_bytes(),
                &ReadOptions::default(),
            )?
            .ok()?;
            let display = Display::build(
                &read.document,
                &Options {
                    reading: karastella_core::project::ReadingDisplay::Ruby,
                    ..Options::default()
                },
            );
            let ui = crate::LyricsView::new().ok()?;
            ui.global::<crate::Kit>().set_touch(true);
            ui.set_overlay(true);
            ui.set_interactive(true);
            ui.set_grips(true);
            ui.set_hint(
                "拖曳左右把手調整寬度・拖曳中央移動・雙指縮放調整字級・點兩下恢復穿透".into(),
            );
            let timing = Rc::new(std::cell::Cell::new(crate::Timing::default()));
            let mut host = crate::SlintHost::new(&ui, timing.clone());
            host.restyle(crate::look_for(None));
            let t2 = timing.clone();
            ui.on_lyric_time(move |_| t2.get().at(0.0) as f32);
            host.show(display.scene_at(5_000), 5_000, false, 1.0, 0.0);
            ui.set_stamp(ui.get_stamp() + 1);
            Some(ui)
        },
    ));
    // 多個清單（design/player §5.3 C1；藍圖）：清單分頁＋「＋」新增
    v.push(shot(
        "bp-player-lists",
        "播放清單：多個清單的分頁（像 foobar2000），目前播的是「通勤」",
        (1280, 800),
        dark,
        || {
            let ui = player_real(5_000, false)?;
            let g = ui.global::<crate::Player>();
            g.set_next_ready(true);
            g.set_lists(model(
                ["播放中", "通勤", "我的最愛", "練習中"]
                    .iter()
                    .map(|t| slint::SharedString::from(*t))
                    .collect(),
            ));
            g.set_list_index(1);
            g.set_queue_source("清單：通勤（8 首、32:58）・隨機播放".into());
            Some(ui)
        },
    ));
    // 清單的其餘操作（design/player §5.9 草稿；藍圖）：長按清單、長按歌、多選、排序與手動排序；控制列多「隨機」
    for (name, cap, mode) in [
        (
            "bp-player-list-menu",
            "長按清單分頁「通勤」：改名…／複製／刪除…（「播放中」沒有這個選單）",
            0,
        ),
        (
            "bp-player-song-menu",
            "長按清單裡的一首：下一首播放／加到清單…（再列出其他清單＋「新清單…」）／從這個清單移除／歌曲資訊",
            1,
        ),
        (
            "bp-player-multi",
            "多選：每列前面的勾選框；底部動作列「已選幾首／加到清單…、移除、全選、取消」",
            2,
        ),
        (
            "bp-player-sort",
            "「排序…」：曲名、演出者、專輯、路徑、長度、歌詞狀態（再點一次反向；改寫清單順序前先確認）、手動排序",
            3,
        ),
        (
            "bp-player-manual-sort",
            "手動排序：每列右邊的把手，拖了改順序、放開時存；控制列的「隨機」開著",
            4,
        ),
    ] {
        v.push(shot(name, cap, (1280, 800), dark, move || {
            let ui = player_real(5_000, false)?;
            let g = ui.global::<crate::Player>();
            g.set_lists_ready(true);
            g.set_list_ops_ready(true);
            g.set_lists(model(
                ["播放中", "通勤", "我的最愛", "練習中"]
                    .iter()
                    .map(|t| slint::SharedString::from(*t))
                    .collect(),
            ));
            g.set_list_index(1);
            g.set_queue_source("清單：通勤（8 首、32:58）".into());
            g.set_shuffle(mode == 4);
            let items =
                |v: &[&str]| model(v.iter().map(|t| slint::SharedString::from(*t)).collect());
            match mode {
                0 => {
                    g.set_sheet_title("通勤".into());
                    g.set_sheet(items(&["改名…", "複製", "—", "刪除…"]));
                    g.set_sheet_x(1000.0);
                    g.set_sheet_y(150.0);
                    g.set_sheet_open(true);
                }
                1 => {
                    g.set_sheet_title("03 樣本曲 C".into());
                    g.set_sheet(items(&[
                        "下一首播放",
                        "加到清單…",
                        "從這個清單移除",
                        "—",
                        "選取多首",
                        "歌曲資訊",
                    ]));
                    g.set_sheet_x(700.0);
                    g.set_sheet_y(330.0);
                    g.set_sheet_open(true);
                }
                2 => {
                    g.set_selecting(true);
                    g.set_checked(model(vec![
                        false, true, true, false, true, false, false, false,
                    ]));
                    g.set_selected_count("已選 3 首".into());
                }
                3 => {
                    g.set_sheet_title("排序".into());
                    g.set_sheet(items(&[
                        "曲名",
                        "演出者",
                        "專輯",
                        "路徑",
                        "長度",
                        "歌詞狀態",
                        "—",
                        "手動排序（拖拉）",
                    ]));
                    g.set_sheet_x(980.0);
                    g.set_sheet_y(200.0);
                    g.set_sheet_open(true);
                }
                _ => g.set_manual_sort(true),
            }
            Some(ui)
        }));
    }
    // 選歌的媒體庫路線（design/player §5.3 C2；藍圖）：資料夾／媒體庫／清單三條路線＋搜尋
    for (name, cap, path, level) in [
        (
            "bp-player-library",
            "選歌：媒體庫路線的第一層（照專輯演出者、演出者、專輯…）",
            "媒體庫",
            0,
        ),
        (
            "bp-player-library-album",
            "選歌：媒體庫 › 專輯演出者 › 樣本演唱者 › 樣本專輯（每首照樣標歌詞狀態）",
            "媒體庫 › 專輯演出者 › 樣本演唱者 › 樣本專輯",
            1,
        ),
    ] {
        v.push(shot(name, cap, (1280, 800), light, move || {
            let ui = player_real(5_000, true)?;
            let g = ui.global::<crate::Player>();
            g.set_next_ready(true);
            g.set_browse_route(1);
            g.set_browse_path(path.into());
            g.set_source_current(0);
            g.set_crumbs(ModelRc::new(VecModel::from(
                path.split(" › ")
                    .map(SharedString::from)
                    .collect::<Vec<_>>(),
            )));
            g.set_browse_can_up(level > 0);
            if level == 0 {
                let cats = [
                    ("專輯演出者", "42 位"),
                    ("演出者", "67 位"),
                    ("專輯", "58 張"),
                    ("類型", "9 種"),
                    ("年份", "1998～2026"),
                    ("最近加入", "30 天內 24 首"),
                ];
                g.set_browse(model(
                    cats.iter()
                        .map(|(n, sub)| crate::PSong {
                            name: (*n).into(),
                            sub: (*sub).into(),
                            length: "".into(),
                            state: 0,
                            playing: false,
                            folder: true,
                            missing: false,
                            loading: false,
                        })
                        .collect(),
                ));
                g.set_browse_selected(-1);
                g.set_selected_title("".into());
                g.set_selected_sub("".into());
            }
            Some(ui)
        }));
    }
    // 選歌的搜尋（design/player §5.10 草稿；藍圖）：結果是平的一串歌（不分資料夾），副標寫它在哪、對到的是歌詞時寫那一句
    for (name, cap, route, kind) in [
        (
            "bp-player-search-folder",
            "搜尋（資料夾路線）：搜整個音樂資料夾（含子資料夾），結果是平的一串；副標＝演出者・所在資料夾，對到歌詞時寫那一句",
            0,
            0,
        ),
        (
            "bp-player-search-library",
            "搜尋（媒體庫路線）：搜媒體庫裡全部的歌；副標＝演出者・專輯",
            1,
            1,
        ),
        (
            "bp-player-search-empty",
            "搜尋找不到：說明搜了哪些欄位＋「清除搜尋」",
            0,
            2,
        ),
    ] {
        v.push(shot(name, cap, (1280, 800), light, move || {
            let ui = player_real(5_000, true)?;
            let g = ui.global::<crate::Player>();
            g.set_next_ready(true);
            g.set_browse_route(route);
            g.set_browse_can_up(false);
            // 搜尋中：頂端照 browse-path 寫（沒有麵包屑）
            g.set_crumbs(ModelRc::default());
            let song = |n: &str, sub: &str, len: &str, state: i32| crate::PSong {
                name: n.into(),
                sub: sub.into(),
                length: len.into(),
                state,
                playing: false,
                folder: false,
                missing: false,
                loading: false,
            };
            match kind {
                0 => {
                    g.set_search_text("雨".into());
                    g.set_browse_path("搜尋「雨」・Music 底下：4 首（曲名 2、歌詞 2）".into());
                    g.set_browse(model(vec![
                        song("09 雨の樣本曲", "樣本演唱者・Music › 歌曲", "3:51", 0),
                        song("12 雨上がり（樣本）", "另一位演唱者・Music › 2024", "4:20", 1),
                        song("01 樣本曲 A", "歌詞：「春の雨が街を濡らす」・Music › 歌曲", "4:00", 0),
                        song("07 樣本曲 G", "歌詞：「雨の音だけ」・Music › 2023 › 練習", "4:41", 0),
                    ]));
                    g.set_browse_selected(2);
                    g.set_selected_title("01 樣本曲 A.flac".into());
                    g.set_selected_sub("Music › 歌曲・歌詞：音檔旁 01 樣本曲 A.lrc".into());
                }
                1 => {
                    g.set_search_text("樣本演唱者".into());
                    g.set_browse_path("搜尋「樣本演唱者」・媒體庫：5 首（演出者 5）".into());
                    g.set_browse(model(vec![
                        song("01 樣本曲 A", "樣本演唱者・樣本專輯", "4:00", 0),
                        song("02 樣本曲 B", "樣本演唱者・樣本專輯", "3:42", 0),
                        song("03 樣本曲 C", "樣本演唱者 feat. 合唱・樣本專輯", "4:15", 0),
                        song("06 樣本曲 F（Remix）", "樣本演唱者・Remix 集", "3:20", 3),
                        song("07 樣本曲 G", "樣本演唱者・（未知的專輯）", "4:41", 5),
                    ]));
                    g.set_browse_selected(-1);
                    g.set_selected_title("".into());
                    g.set_selected_sub("".into());
                }
                _ => {
                    g.set_search_text("xyz".into());
                    g.set_browse_path("搜尋「xyz」・Music 底下".into());
                    g.set_browse(model(Vec::new()));
                    g.set_browse_empty_text(
                        "找不到「xyz」。搜尋範圍為曲名、演出者、專輯與歌詞內文（歌詞僅搜尋有歌詞檔的歌曲）。".into(),
                    );
                    g.set_browse_empty_action("清除搜尋".into());
                    g.set_browse_selected(-1);
                    g.set_selected_title("".into());
                    g.set_selected_sub("".into());
                }
            }
            Some(ui)
        }));
    }
    // 「自訂」的選欄位（design/player §5.11 草稿；藍圖）：全部欄位照分區兩欄，勾了才列
    // 矮的那一張（電視）：卡片不超過畫面，中間捲動，標題與按鈕看得到；框停在右欄最後一列
    for (name, size, last) in [
        ("bp-player-info-fields", (1280, 800), false),
        ("bp-player-info-fields-tv", (960, 540), true),
    ] {
        v.push(shot(
            name,
            "歌曲資訊「自訂」的「選欄位…」：全部欄位照分區分兩欄勾選（曲目、歌詞｜檔案），勾了就列（背後的資訊分頁跟著變）；「還原預設」回到曲名、演出者、作曲、同步、格式",
            size,
            dark,
            move || {
                use slint::Model;
                let ui = player_real(5_000, false)?;
                let g = ui.global::<crate::Player>();
                g.set_info_ready(true);
                g.set_side_tab(1);
                g.set_info_level(3);
                g.set_info(model(info_rows(3)));
                let on = crate::player_info::CUSTOM_DEFAULT;
                let col = |sections: &[&str]| {
                    let row = |section: &str, label: &str, key: &str| crate::PField {
                        section: section.into(),
                        label: label.into(),
                        on: on.contains(&label),
                        key: key.into(),
                    };
                    let mut v = Vec::new();
                    for sec in sections {
                        v.push(row(sec, "", ""));
                        v.extend(
                            crate::player_info::FIELDS
                                .iter()
                                .filter(|(_, _, s)| s == sec)
                                .map(|(k, l, _)| row("", l, k)),
                        );
                    }
                    model(v)
                };
                g.set_fields_a(col(&["曲目", "歌詞"]));
                g.set_fields_b(col(&["檔案"]));
                g.set_fields_open(true);
                if last {
                    crate::player_focus::apply_safe_area(&ui, true);
                    let n = g.get_fields_b().row_count();
                    g.set_keys_shown(true);
                    g.set_focus_block(crate::player_focus::id::FIELDS_B);
                    // 畫出來之後才走到最後一列（捲動看的是框換位置的那一刻）
                    let w = ui.as_weak();
                    slint::Timer::single_shot(std::time::Duration::from_millis(1), move || {
                        if let Some(u) = w.upgrade() {
                            u.global::<crate::Player>()
                                .set_focus_i(i32::try_from(n).unwrap_or(1) - 1);
                        }
                    });
                }
                Some(ui)
            },
        ));
    }
    // 歌曲資訊（design/player §5.5 E；藍圖）：右側「資訊」分頁的四種程度
    for (name, cap, level) in [
        (
            "bp-player-info-basic",
            "歌曲資訊：基本（曲名、演出者、專輯）",
            0,
        ),
        (
            "bp-player-info-medium",
            "歌曲資訊：中等（＋作詞作曲編曲、年份、曲目、類型、長度、歌詞）",
            1,
        ),
        (
            "bp-player-info-detail",
            "歌曲資訊：詳細（＋格式、位元速率、取樣率、位元深度、檔案）",
            2,
        ),
        (
            "bp-player-info-custom",
            "歌曲資訊：自訂（自己挑欄位；下面「選欄位…」）",
            3,
        ),
    ] {
        v.push(shot(name, cap, (1280, 800), dark, move || {
            let ui = player_real(5_000, false)?;
            let g = ui.global::<crate::Player>();
            g.set_info_ready(true);
            g.set_side_tab(1);
            g.set_info_level(level);
            g.set_info(model(info_rows(level)));
            Some(ui)
        }));
    }
    // 做好的資訊分頁（完成後和藍圖對照）：真的 player_info 排出的列（合成的標籤）；直放的抽屜在初始化時照寬度收起，出圖打不開，同清單抽屜的位置
    {
        v.push(shot(
            "player-info-land",
            "歌曲資訊（做好的）：右側「資訊」分頁、中等；資訊列由 player_info 照合成的標籤排出",
            (1280, 800),
            dark,
            move || {
                let ui = player_real(5_000, false)?;
                let g = ui.global::<crate::Player>();
                g.set_info_ready(true);
                g.set_side_tab(1);
                g.set_info_level(1);
                let mut i = crate::player_info::InfoInput::default();
                i.tags.title = vec!["樣本曲 A".into()];
                i.tags.artist = vec!["樣本演唱者".into(), "範例歌手".into()];
                i.tags.album_artist = vec!["樣本演唱者".into()];
                i.tags.album = vec!["樣本專輯".into()];
                i.tags.composer = vec!["某作曲人".into()];
                i.tags.lyricist = vec!["某作詞人".into()];
                i.tags.date = Some("2024".into());
                i.tags.track = Some(1);
                i.tags.track_total = Some(12);
                i.tags.genre = vec!["J-Pop".into()];
                i.tags.duration_ms = Some(240_000);
                i.sync = Some(crate::player::Sync::Word);
                i.lyric_from = "音檔旁：01 樣本曲 A.lrc".into();
                i.lyric = Some(crate::player::LyricFacts {
                    sync: crate::player::Sync::Word,
                    format: Some("a2".into()),
                    reading: true,
                    translation: true,
                    romanization: false,
                    simultaneous: false,
                });
                let id = |s: &str| s.to_string();
                g.set_info(model(
                    crate::player_info::info_rows(&i, 1, &id)
                        .into_iter()
                        .map(|r| crate::PInfoRow {
                            section: r.section.into(),
                            label: r.label.into(),
                            value: r.value.into(),
                        })
                        .collect(),
                ));
                Some(ui)
            },
        ));
    }
    for (name, cap, page) in [
        (
            "bp-tab-settings-behavior",
            "Android 新版設定：行為頁（PC 同一份設定畫面＋Android 才有的列；觸控尺寸）",
            "行為",
        ),
        (
            "bp-tab-settings-discovery",
            "Android 新版設定：歌詞探索頁（同上）",
            "歌詞探索",
        ),
        (
            "bp-settings-caffeine",
            "螢幕常亮（player §5.1、§5.7）：行為頁在「點穿過去」下面多一組；通知與快速設定是系統畫的——浮動歌詞的通知多一個動作「螢幕常亮：開」（顯示目前的開關，按了變「螢幕常亮：關」），快速設定一格「Karastella 常亮」（副標「開／關」；浮動歌詞沒開時不能按），兩者同一個開關、只影響這一次",
            "行為+常亮",
        ),
        (
            "bp-settings-media-focus",
            "播放控制（player §5.2、§5.8）：Android 新版設定多一頁「播放」，八種情境各自選處置（預設照主流播放器）；「恢復」只在因為那個情境才暫停時做，恢復前等約 1 秒、音量漸大",
            "播放+焦點",
        ),
    ] {
        v.push(shot(name, cap, (1280, 800), light, move || {
            settings_bp(page)
        }));
    }
    for (name, cap, size) in [
        (
            "qtap-tab-land",
            "快速打點實際畫面（橫放 1280×800）",
            (1280, 800),
        ),
        (
            "qtap-tab-port",
            "快速打點實際畫面（直放 800×1280）",
            (800, 1280),
        ),
        (
            "qtap-phone-port",
            "快速打點實際畫面（手機直放 412×915）",
            (412, 915),
        ),
        (
            "qtap-phone-land",
            "快速打點實際畫面（手機橫放 915×412）",
            (915, 412),
        ),
    ] {
        v.push(shot(name, cap, size, light, qtap_real));
    }
    v
}

/// 快速打點的樣本歌：合成句子，第 13 行蓋了兩個字，後面的還沒蓋。
pub fn qtap_song() -> Option<crate::tapping::Tapper> {
    let mut t = qtap_open(false)?;
    t.click(12, 0);
    t.stamp(41_200, true);
    t.stamp(41_620, true);
    Some(t)
}

/// 同一首、照全假名打點：讀音原本一拍一拍切開，「這一行重來」之後照那幾拍畫，游標在第 4 拍（「雨」的「あ」）。
pub fn qtap_song_kana() -> Option<crate::tapping::Tapper> {
    let mut t = qtap_open(true)?;
    t.click(12, 0);
    for at in [41_200, 41_420, 41_660] {
        t.stamp(at, true);
    }
    Some(t)
}

/// 樣本歌，第 13～16 行還沒打。`kana`：讀音帶逐拍的時間、打點對象是假名。
fn qtap_open(kana: bool) -> Option<crate::tapping::Tapper> {
    use std::fmt::Write as _;
    let mut lrc = String::from(
        "@Ruby1=鐘,かね\n@Ruby2=鳴,な\n@Ruby3=春,はる\n@Ruby4=雨,あめ\n@Ruby5=街,まち\n@Ruby6=濡,ぬ\n@Ruby7=白,しろ\n@Ruby8=傘,かさ\n@Ruby9=花,はな\n@Ruby10=咲,さ\n@Ruby11=風,かぜ\n@Ruby12=窓,まど\n",
    );
    if kana {
        // 兩拍的讀音：第二拍寫出自己的時間
        for (whole, split) in [
            ("かね", "か[00:00.10]ね"),
            ("はる", "は[00:00.10]る"),
            ("あめ", "あ[00:00.10]め"),
            ("まち", "ま[00:00.10]ち"),
            ("しろ", "し[00:00.10]ろ"),
            ("かさ", "か[00:00.10]さ"),
            ("はな", "は[00:00.10]な"),
            ("かぜ", "か[00:00.10]ぜ"),
            ("まど", "ま[00:00.10]ど"),
        ] {
            lrc = lrc.replacen(whole, split, 1);
        }
    }
    let stamp = |ms: i64| {
        format!(
            "{:02}:{:02}.{:02}",
            ms / 60_000,
            ms / 1000 % 60,
            ms % 1000 / 10
        )
    };
    let mut lines: Vec<(i64, &str)> = (0..11).map(|i| (3_000 * (i + 1), "ラララ")).collect();
    lines.extend([
        (38_100, "遠くで鐘が鳴っていた"),
        (41_200, "春の雨が街を濡らす"),
        (45_000, "白い傘の花が咲く"),
        (49_000, "風が窓をたたいて"),
        (53_000, "灯りがひとつ消えるまで"),
    ]);
    for (at, text) in lines {
        let _ = write!(lrc, "[{}]", stamp(at));
        for (k, c) in text.chars().enumerate() {
            let _ = write!(lrc, "<{}>{c}", stamp(at + 200 * k as i64));
        }
        let end = at + 200 * text.chars().count() as i64;
        let _ = writeln!(lrc, "<{}>", stamp(end));
    }
    let mut t = crate::tapping::Tapper::open(lrc.into_bytes(), "lrc", "樣本曲 A.lrc").ok()?;
    if kana {
        t.set_target(3);
    }
    for l in 12..16 {
        t.restart_line(l);
    }
    Some(t)
}

/// 快速打點的實際畫面（新版：播放器開著時的打點排法）：排法和程式同一份（`tap_screen::tap_lines`），視窗大小變了會重新切列。
fn qtap_real() -> Option<crate::LyricsView> {
    let t = qtap_song()?;
    let ui = crate::LyricsView::new().ok()?;
    ui.global::<crate::Kit>().set_touch(true);
    ui.global::<crate::Player>().set_on(true);
    ui.set_tap_mode(true);
    ui.set_tap_title("01 樣本曲 A".into());
    ui.set_tap_clock(crate::tapping::clock_text(42_310, 240_000).into());
    ui.set_tap_playing(true);
    crate::tap_screen::tap_refresh(&ui, &t, None);
    let w = ui.as_weak();
    ui.on_tap_relayout(move || {
        if let Some(ui) = w.upgrade() {
            crate::tap_screen::tap_lines(&ui, &t);
        }
    });
    Some(ui)
}

/// 設定樣稿的一個欄位（其他欄照預設）。
fn sf(kind: i32, label: &str) -> crate::SField {
    crate::SField {
        idx: 0,
        kind,
        label: label.into(),
        text: SharedString::new(),
        folders: model(Vec::new()),
        singers: model(Vec::new()),
        table: model(Vec::new()),
        options: model(Vec::new()),
        index: 0,
        checked: false,
        value: 0,
        minimum: 0,
        maximum: 0,
        suffix: SharedString::new(),
        swatch: slint::Color::from_rgb_u8(0, 0, 0),
        enabled: true,
        state: SharedString::new(),
        resettable: false,
        open: false,
        mn: SharedString::new(),
        lpre: SharedString::new(),
        lch: SharedString::new(),
        lpost: SharedString::new(),
    }
}

fn row(items: Vec<crate::SField>) -> crate::SRow {
    crate::SRow {
        items: model(items),
    }
}

fn check(label: &str, on: bool) -> crate::SRow {
    let mut f = sf(1, label);
    f.checked = on;
    row(vec![f])
}

fn note(text: &str) -> crate::SRow {
    // 說明文字放在 label（和 PC 的設定畫面同一個寫法）
    row(vec![sf(3, text)])
}

fn choice(label: &str, opts: &[&str], index: i32) -> crate::SRow {
    let mut f = sf(0, label);
    f.options = model(opts.iter().map(|o| SharedString::from(*o)).collect());
    f.index = index;
    row(vec![f])
}

/// Android 新版的設定頁（tablet-adaptation §2、§8 T-3）：頁序照 PC，Android 用不到的頁（熱鍵、播放器）不放。
const ANDROID_PAGES: [&str; 8] = [
    "顯示",
    "字型與語系",
    "樣式包",
    "位置",
    "行為",
    "時間",
    "歌詞探索",
    "一般",
];

/// Android 才有的列放進「行為」頁（系統匣的兩列在 Android 沒有，拿掉）。
fn behavior_rows() -> Vec<crate::SRow> {
    let mut idle = sf(2, "互動模式閒置多久回到穿透：");
    idle.value = 0;
    idle.maximum = 3600;
    idle.suffix = "秒".into();
    vec![
        check("浮動歌詞（顯示在其他 App 上面）", true),
        note("初次開啟時，將引導您前往系統設定，允許「顯示在其他應用程式上層」。"),
        check("浮動歌詞可以點穿過去", true),
        note(
            "開著時點得到後面的 App，整體不透明度最多 80%（Android 的規定）；關掉時歌詞那一條擋住觸控、完全不透明。",
        ),
        choice("浮動歌詞每秒格數：", &["30", "60（建議）", "120"], 1),
        check("跟隨其他音樂 App 的歌曲", false),
        note(
            "需允許「通知存取」，才能讀取其他 App 正在播放的內容；歌詞依下方「歌詞探索」的設定尋找。",
        ),
        row(vec![idle]),
        note(
            "互動模式可以拖移浮動歌詞；設了秒數時，閒置這麼久沒動就回到穿透。也可以從通知列切換。",
        ),
    ]
}

/// 螢幕常亮（player §5.1、§5.7）：行為頁「點穿過去」那一組下面多一組；電量那一列沒勾時下一列變灰。
fn caffeine_rows() -> Vec<crate::SRow> {
    let mut v = behavior_rows();
    let mut pct = sf(0, "電量低於：");
    pct.options = model(
        ["5%", "10%", "15%", "20%", "30%"]
            .iter()
            .map(|o| SharedString::from(*o))
            .collect(),
    );
    pct.index = 2;
    pct.enabled = false;
    let group = vec![
        check("浮動歌詞開著時螢幕保持亮著", true),
        note(
            "僅在螢幕開啟且未鎖定時有效；鎖定畫面依系統的逾時設定關閉（避免誤觸後螢幕持續亮起）。可從浮動歌詞的通知或快速設定的「{app} 常亮」僅關閉本次。",
        ),
        choice(
            "暫停多久後不再保持亮著：",
            &["1 分鐘", "5 分鐘", "10 分鐘（建議）", "30 分鐘", "一直保持"],
            2,
        ),
        check("電量低且未充電時，不保持螢幕開啟", false),
        row(vec![pct]),
    ];
    // 放在「點穿過去」的說明後面（behavior_rows 的第 4 列之後）
    v.splice(4..4, group);
    v
}

/// 播放控制（player §5.8）：八種情境各一列，選項只放那個情境開放的；「不理會」「不暫停」的後果寫在說明。
fn focus_rows() -> Vec<crate::SRow> {
    vec![
        note(
            "其他 App 或系統需要發出聲音時，{app} 的處理方式。僅在因該情況而暫停時才會自動恢復；若是您自行按下暫停，之後不會自動播放。",
        ),
        choice(
            "其他 App 開始播放時（音樂、影片）：",
            &["暫停", "暫停，對方結束後恢復", "不處理（同時發出聲音）"],
            0,
        ),
        choice(
            "短暫插播（導航語音、語音助理）：",
            &["暫停，結束後恢復", "暫停", "不處理（同時發出聲音）"],
            0,
        ),
        choice(
            "可以壓低音量的插播（通知音）：",
            &["壓低音量，結束後恢復", "暫停，結束後恢復", "不理會"],
            0,
        ),
        choice(
            "來電、通話中：",
            &[
                "暫停（掛掉後自己按播放）",
                "暫停，掛掉後恢復",
                "不暫停（繼續播放）",
            ],
            0,
        ),
        choice("鬧鐘響起：", &["同「短暫插播」", "暫停"], 0),
        choice(
            "拔除有線耳機時：",
            &["暫停", "不暫停，改從喇叭播（先警告）", "不暫停也不警告"],
            0,
        ),
        choice(
            "藍牙耳機或喇叭斷線：",
            &["暫停", "不暫停，改從喇叭播（先警告）", "不暫停也不警告"],
            0,
        ),
        choice(
            "接回耳機或藍牙：",
            &["不動", "自動繼續（因斷線而暫停時）"],
            0,
        ),
        note(
            "恢復時先等約 1 秒、音量由小漸大，避免插播一結束就突然大聲。「不暫停」時聲音會從喇叭放出來。",
        ),
    ]
}

/// Android 才有的列放進「歌詞探索」頁。
fn discovery_rows() -> Vec<crate::SRow> {
    let mut order = sf(6, "");
    order.folders = model(
        [
            ("工作目錄", true),
            ("音檔旁（同名）", true),
            ("歌詞資料夾", true),
            ("內嵌歌詞", true),
        ]
        .iter()
        .map(|(p, on)| crate::SFolder {
            path: (*p).into(),
            recursive: *on,
        })
        .collect(),
    );
    let mut work = sf(8, "工作資料夾：");
    work.text = "App 資料夾（Android/data/io.github.karastella/files）".into();
    let mut folders = sf(5, "歌詞資料夾：");
    folders.folders = model(vec![
        crate::SFolder {
            path: "karastella_lyrics（共用空間）".into(),
            recursive: true,
        },
        crate::SFolder {
            path: "Music/Lyrics（系統授權，已同步 57 個檔）".into(),
            recursive: true,
        },
    ]);
    // 「所有檔案存取權」降成進階（android-flows §3.3）：放在這一頁最後、分隔線下面（settings_host 同一個排法）
    vec![
        note("歌詞的搜尋順序（僅搜尋已勾選的項目；順序較前者優先）："),
        row(vec![order]),
        row(vec![work]),
        row(vec![folders]),
        note(
            "「新增…」將開啟系統的資料夾選擇畫面；已開啟所有檔案存取權時，將直接使用該資料夾的路徑。",
        ),
        check("模糊比對檔名", true),
        note("完全相同的檔名找不到時，再忽略括號裡的註記與語言、版本之類的後綴比一次。"),
        row(vec![sf(17, "")]),
        note(
            "進階（多數情況不需要）：以媒體庫或「＋ 加入資料夾…」選歌、以系統的資料夾選取設定歌詞資料夾，均不需要此權限。",
        ),
        check("直接讀音樂與歌詞（所有檔案存取權）", false),
        note(
            "開啟後將直接讀取 Music 與 karastella_lyrics；寫入一律只寫入工作資料夾。關閉時使用系統的資料夾選取授權，歌詞將複製至 App 資料夾的 lyrics/。",
        ),
    ]
}

fn settings_bp(page: &str) -> Option<crate::SettingsWindow> {
    let w = crate::SettingsWindow::new().ok()?;
    w.global::<crate::Kit>().set_touch(true);
    let tx = |s: &str| SharedString::from(s);
    w.set_text(crate::SettingsText {
        title: tx("桌面歌詞的設定"),
        message: tx("變更會即時套用到浮動歌詞；按「確定」才會儲存。"),
        cancel: tx("取消"),
        ok: tx("確定"),
        clear: tx("清除"),
        recording: tx("請按組合鍵…"),
        add: tx("新增…"),
        recursive: tx("含子資料夾"),
        remove: tx("移除"),
        up: tx("上移"),
        down: tx("下移"),
        clear_confirm: tx("要清除嗎？"),
        font_add: tx("新增備用字型…"),
        font_reset: tx("重設為預設"),
        font_up: tx("上移"),
        font_down: tx("下移"),
        font_change: tx("變更字型…"),
        open_folder: tx("開啟所在資料夾"),
        font_pick: tx("選這個字型"),
        font_filter: tx("篩選"),
        font_none: tx("沒有"),
        font_manage: "".into(),
    });
    w.set_pages(model(
        ANDROID_PAGES
            .iter()
            .map(|p| slint::StandardListViewItem::from(*p))
            .collect(),
    ));
    let caffeine = page.ends_with("+常亮");
    let focus = page.ends_with("+焦點");
    let page = page.trim_end_matches("+常亮").trim_end_matches("+焦點");
    if focus {
        // 新的一頁「播放」排在「行為」後面（藍圖：頁序另列）
        let mut pages: Vec<&str> = ANDROID_PAGES.to_vec();
        pages.insert(5, "播放");
        w.set_pages(model(
            pages
                .iter()
                .map(|p| slint::StandardListViewItem::from(*p))
                .collect(),
        ));
        w.set_page(5);
        w.set_rows(model(focus_rows()));
        return Some(w);
    }
    w.set_page(i32::try_from(ANDROID_PAGES.iter().position(|p| *p == page)?).ok()?);
    w.set_rows(model(if caffeine {
        caffeine_rows()
    } else if page == "行為" {
        behavior_rows()
    } else {
        discovery_rows()
    }));
    Some(w)
}
