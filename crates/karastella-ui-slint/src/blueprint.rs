//! 藍圖樣稿的假資料：只給 `cargo xtask ui-shots` 畫圖用，不接任何邏輯。
//! 句子是合成的樣本（不是歌詞）。

use slint::{ModelRc, SharedString, VecModel};

fn sv(v: &[&str]) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        v.iter().map(|s| SharedString::from(*s)).collect::<Vec<_>>(),
    ))
}

/// 一行的單位：（ルビ, 字, 開始秒數）；`sel`：選到第幾個；`sung`：唱到第幾個（不含）。
fn units(list: &[(&str, &str, f64)], sel: Option<usize>, sung: usize) -> ModelRc<crate::BpUnit> {
    ModelRc::new(VecModel::from(
        list.iter()
            .enumerate()
            .map(|(i, (r, t, s))| crate::BpUnit {
                ruby: (*r).into(),
                text: (*t).into(),
                time: if *s < 0.0 {
                    "—".into()
                } else {
                    format!("00:{s:06.3}").into()
                },
                timed: *s >= 0.0,
                selected: sel == Some(i),
                sung: i < sung,
                cursor: false,
                trail: t.ends_with(' '),
            })
            .collect::<Vec<_>>(),
    ))
}

const L1: &[(&str, &str, f64)] = &[
    ("あさ", "朝", 0.5),
    ("", "の", 0.8),
    ("ひかり", "光", 1.0),
    ("", "が", 1.4),
    ("まど", "窓", 1.6),
    ("", "に", 1.9),
    ("とど", "届", 2.1),
    ("", "く", 2.4),
];
const L2: &[(&str, &str, f64)] = &[
    ("しず", "静", 3.0),
    ("", "か", 3.3),
    ("", "な", 3.5),
    ("へや", "部屋", 3.7),
    ("", "で", 4.1),
];
const L3: &[(&str, &str, f64)] = &[
    ("しろ", "白", 5.0),
    ("", "い", 5.3),
    ("かみ", "紙", 5.5),
    ("", "に", 5.8),
    ("せん", "線", 6.0),
    ("", "を", 6.3),
    ("ひ", "引", 6.5),
    ("", "く", 6.8),
];
const L4: &[(&str, &str, f64)] = &[
    ("", "明日", -1.0),
    ("", "の", -1.0),
    ("", "予定", -1.0),
    ("", "を", -1.0),
    ("", "書", -1.0),
    ("", "き", -1.0),
    ("", "出", -1.0),
    ("", "して", -1.0),
];

fn sub(n: &str, head: &str, text: &str) -> crate::BpRow {
    let n = n.to_string();
    crate::BpRow {
        number: n.as_str().into(),
        mark: 0,
        head: head.into(),
        singer: "".into(),
        sub: true,
        kind: 1,
        current: false,
        selected: false,
        units: units(&[("", text, 0.0)], None, 0),
    }
}

/// 介面的字（照 Qt 版 apps/i18n 的用語；沒有的照各語言軟體的慣例）。
struct Words {
    menubar: &'static str,
    tap_mode: &'static str,
    prompt: &'static str,
    view: &'static str,
    revert: &'static str,
    roles: &'static str,
    cols: [&'static str; 4],
    preview: &'static str,
    selected: &'static str,
    empty_table: &'static str,
    empty_audio: &'static str,
    empty_preview: &'static str,
    empty_props: &'static str,
    targets: [&'static str; 4],
    lanes: [&'static str; 4],
    tabs: [&'static str; 4],
    props: [&'static str; 5],
    none: &'static str,
    workdir: &'static str,
    calib: &'static str,
    diag: &'static str,
    tapping: &'static str,
    table: &'static str,
    translation: &'static str,
    harmony: &'static str,
    next_station: &'static str,
    zoom: [&'static str; 4],
}

fn words(code: &str) -> Words {
    match code {
        "ja" => Words {
            menubar: "ファイル(F)   編集(E)   表示(V)   歌詞(L)   再生(P)   タイムタグ(T)   ツール(O)   ヘルプ(H)        ← システム標準のメニューバー（イメージ）",
            tap_mode: "タップモード",
            prompt: "ファイルを開いたときに認識しました：4 行を翻訳トラックに分けました。",
            view: "表示…",
            revert: "元に戻す",
            roles: "役割が違う？",
            cols: ["#", "開始時刻", "アーティスト", "単位"],
            preview: "ライブプレビュー",
            selected: "選択中：2 行目「か」",
            empty_table: "ファイルを開く（Ctrl+O）、歌詞のテキストを貼り付ける（Ctrl+V）、または新しいプロジェクトを作成します。",
            empty_audio: "音声ファイル未読み込み（Ctrl+Shift+O）",
            empty_preview: "（歌詞なし）",
            empty_props: "選択していないときは、プロジェクトの情報（音声ファイル、長さ、出力デバイスの補正値）を表示します。",
            targets: ["行頭", "1 文字ずつ", "読みの行", "かな"],
            lanes: ["波形", "メインの歌詞", "読み", "翻訳"],
            tabs: ["プロパティ", "読み", "翻訳", "検証"],
            props: ["開始", "終了", "読み", "アーティスト", "パート"],
            none: "（なし）",
            workdir: "作業フォルダー：Karastella",
            calib: "Bluetooth スピーカー（補正 −42 ms）",
            diag: "エラー 0／警告 2",
            tapping: "タップ中／IME オフ",
            table: "表 100%",
            translation: "〈翻訳〉",
            harmony: "ハモリ",
            next_station: "タップ中：次は 2 行目「か」（F／J でタップ）",
            zoom: [
                "全体",
                "選択範囲",
                "追従：ページ送り ▾",
                "ウィンドウに合わせる",
            ],
        },
        "en" => Words {
            menubar: "File   Edit   View   Lyrics   Playback   Timing   Tools   Help        ← native menu bar (placeholder)",
            tap_mode: "Tap mode",
            prompt: "Recognized on opening: 4 lines moved to a translation track.",
            view: "View…",
            revert: "Revert",
            roles: "Wrong roles?",
            cols: ["#", "Start", "Artists", "Units"],
            preview: "Live Preview",
            selected: "Selected: line 2 “か”",
            empty_table: "Open a file (Ctrl+O), paste lyrics text (Ctrl+V), or create a new project.",
            empty_audio: "No audio loaded (Ctrl+Shift+O)",
            empty_preview: "(No lyrics)",
            empty_props: "With nothing selected, this shows the project: audio file, length, and the output device's latency correction.",
            targets: ["Line", "Word", "Reading line", "Kana"],
            lanes: ["Waveform", "Main lyrics", "Readings", "Translation"],
            tabs: ["Properties", "Readings", "Translation", "Validation"],
            props: ["Start", "End", "Reading", "Artists", "Part"],
            none: "(None)",
            workdir: "Working folder: Karastella",
            calib: "Bluetooth Speaker (−42 ms)",
            diag: "Errors 0 / Warnings 2",
            tapping: "Tapping / input method off",
            table: "Table 100%",
            translation: "〈Translation〉",
            harmony: "Harmony",
            next_station: "Tapping: next is line 2 “か” (tap F / J)",
            zoom: ["Fit", "Selection", "Follow: page ▾", "Fit to panel"],
        },
        _ => Words {
            menubar: "檔案(F)   編輯(E)   檢視(V)   歌詞(L)   播放(P)   時間標籤(T)   工具(O)   說明(H)        ← 系統原生選單列（示意）",
            tap_mode: "打點模式",
            prompt: "開檔時已辨識：4 行分到翻譯軌。",
            view: "檢視…",
            revert: "還原",
            roles: "角色不對？",
            cols: ["#", "行頭", "演唱者", "單位"],
            preview: "即時預覽",
            selected: "已選取：第 2 行「か」",
            empty_table: "開啟檔案（Ctrl+O）、貼上歌詞文字（Ctrl+V），或新增專案。",
            empty_audio: "尚未載入音訊（Ctrl+Shift+O）",
            empty_preview: "（沒有歌詞）",
            empty_props: "沒有選取時顯示專案資訊：音檔、長度、輸出裝置的校正值。",
            targets: ["行頭", "逐字", "讀音行", "假名"],
            lanes: ["波形", "主歌詞", "讀音", "翻譯"],
            tabs: ["屬性", "讀音", "翻譯", "驗證"],
            props: ["開始", "結束", "讀音", "演唱者", "聲部"],
            none: "（沒有）",
            workdir: "工作目錄：Karastella",
            calib: "藍牙喇叭（校正 −42 ms）",
            diag: "錯 0／警 2",
            tapping: "打點中／輸入法已關閉",
            table: "表 100%",
            translation: "〈翻譯〉",
            harmony: "和聲",
            next_station: "打點中：下一站是第 2 行「か」（按 F／J 打點）",
            zoom: ["整首", "選取", "跟隨：翻頁 ▾", "符合預覽框"],
        },
    }
}

/// 打點中的樣稿：游標停在第 2 行的「か」；第 1 行底下有雙行的假名行與一列同時歌詞（和聲），時間軸多一列和聲。
#[must_use]
pub fn studio_main_tap(code: &str) -> Option<crate::BpStudioMain> {
    let w = studio_main(code, false, false, (1440, 900))?;
    let wd = words(code);
    let kana: &[(&str, &str, f64)] = &[
        ("", "あさ", 0.5),
        ("", "の", 0.8),
        ("", "ひかり", 1.0),
        ("", "が", 1.4),
        ("", "まど", 1.6),
        ("", "に", 1.9),
        ("", "とど", 2.1),
        ("", "く", 2.4),
    ];
    let harmony: &[(&str, &str, f64)] =
        &[("", "ひかり", 1.0), ("", "が", 1.4), ("", "とどく", 2.1)];
    let mk = |list: &[(&str, &str, f64)], kind: i32, number: String, head: &str, sung: usize| {
        crate::BpRow {
            number: number.as_str().into(),
            mark: 0,
            head: head.into(),
            singer: "".into(),
            sub: false,
            kind,
            current: false,
            selected: false,
            units: units(list, None, sung),
        }
    };
    let rows: Vec<crate::BpRow> = {
        use slint::Model;
        let old = w.get_rows();
        let mut v: Vec<crate::BpRow> = old.iter().collect();
        // 第 1 行之後：假名行（雙行）、同時歌詞（和聲）——在翻譯列之前
        v.insert(1, mk(kana, 3, String::new(), "", 8));
        v.insert(
            2,
            mk(harmony, 2, format!("〈{}〉#1", wd.harmony), "00:01.000", 3),
        );
        // 打點游標：第 2 行的「か」（選取的框換成游標）
        if let Some(r) = v.get_mut(4) {
            let us: Vec<crate::BpUnit> = r
                .units
                .iter()
                .enumerate()
                .map(|(i, mut u)| {
                    u.selected = false;
                    u.cursor = i == 1;
                    u.time = if i >= 1 { "—".into() } else { u.time };
                    u.timed = i < 1;
                    u
                })
                .collect();
            r.units = ModelRc::new(VecModel::from(us));
        }
        v
    };
    w.set_rows(ModelRc::new(VecModel::from(rows)));
    // 時間軸多一列和聲
    {
        use slint::Model;
        let mut blocks: Vec<crate::BpBlock> = w.get_blocks().iter().collect();
        let px = 168.0f32;
        for (s, e, text) in [
            (1.0f32, 1.4f32, "ひかり"),
            (1.4, 2.1, "が"),
            (2.1, 2.7, "とどく"),
        ] {
            blocks.push(crate::BpBlock {
                x: s * px,
                w: (e - s) * px,
                text: text.into(),
                lane: 3,
                selected: false,
            });
        }
        // 打點中：第 2 行「か」之後還沒蓋
        blocks.retain(|b| !((b.lane == 0 || b.lane == 1) && b.x > 3.2 * px && b.x < 4.5 * px));
        w.set_blocks(ModelRc::new(VecModel::from(blocks)));
    }
    w.set_simul_lane(true);
    // 狀態列：打點中寫下一站（tap-flow）
    {
        use slint::Model;
        let mut texts: Vec<slint::SharedString> = w.get_texts().iter().collect();
        if let Some(x) = texts.get_mut(11) {
            *x = wd.next_station.into();
        }
        w.set_texts(ModelRc::new(VecModel::from(texts)));
    }
    let mut lanes = vec![""];
    lanes.extend([
        wd.lanes[0],
        wd.lanes[1],
        wd.lanes[2],
        wd.harmony,
        wd.lanes[3],
    ]);
    w.set_lanes(sv(&lanes));
    Some(w)
}

/// 時間軸的方塊與波形：`px`＝每秒幾 px、`start`＝畫面左緣是第幾秒。
fn timeline(px: f32, start: f32) -> (Vec<crate::BpBlock>, Vec<f32>) {
    let at = |sec: f32| (sec - start) * px;
    let mut blocks = Vec::new();
    for (lane_units, next_end) in [(L1, 2.7f64), (L2, 4.4), (L3, 7.1)] {
        for (i, (r, t, s)) in lane_units.iter().enumerate() {
            let e = lane_units.get(i + 1).map_or(next_end, |x| x.2);
            let (x, w) = (at(*s as f32), (e - s) as f32 * px);
            blocks.push(crate::BpBlock {
                x,
                w,
                text: (*t).into(),
                lane: 0,
                selected: (*s - 3.3).abs() < 1e-9,
            });
            if !r.is_empty() {
                blocks.push(crate::BpBlock {
                    x,
                    w,
                    text: (*r).into(),
                    lane: 1,
                    selected: false,
                });
            }
        }
    }
    for (s, e, t) in [
        (0.5f32, 2.7f32, "晨光照到窗邊"),
        (3.0, 4.4, "在安靜的房間裡"),
        (5.0, 7.1, "在白紙上畫線"),
    ] {
        blocks.push(crate::BpBlock {
            x: at(s),
            w: (e - s) * px,
            text: t.into(),
            lane: 2,
            selected: false,
        });
    }
    blocks.retain(|b| b.x + b.w > 0.0 && b.x < 1352.0);
    // 波形（合成）：每 4 px 一條，照歌曲的時間取樣（放大時一條代表的時間變短）
    let wave: Vec<f32> = (0..338)
        .map(|i| {
            let sec = start + i as f32 * 4.0 / px;
            let x = sec * 42.0;
            let sung =
                (0.5..2.7).contains(&sec) || (3.0..4.4).contains(&sec) || (5.0..7.1).contains(&sec);
            let env = if sung { 0.8 } else { 0.15 };
            (env * (0.55 + 0.45 * (x * 0.37).sin().abs() * (x * 0.11).cos().abs())).clamp(0.04, 1.0)
        })
        .collect();
    (blocks, wave)
}

/// 人體工學（docs/design/studio-ergonomics.md；只畫中文）：`which`＝"preview-top"（預覽放上方的完整預覽，預設）、
/// "preview-strip"（上方的精簡條）、"preview-hidden"（預覽收起）、
/// "table-zoom"（歌詞表放大到 130%）、"timeline-zoom"（時間軸放大：每秒 420 px、浮出範圍）。
#[must_use]
pub fn studio_main_ergo(which: &str) -> Option<crate::BpStudioMain> {
    let w = studio_main("zh", false, false, (1440, 900))?;
    let status = |extra: &str| {
        let f = [
            "藍圖樣本.lrc ●",
            "工作目錄：Karastella",
            "A2",
            "藍牙喇叭（校正 −42 ms）",
            "錯 0／警 2",
            extra,
        ];
        sv(&f)
    };
    match which {
        "preview-top" | "preview-strip" | "preview-hidden" => {
            w.set_pv_mode(match which {
                "preview-top" => 1,
                "preview-strip" => 2,
                _ => 3,
            });
            w.set_status_fields(status("表 100%"));
        }
        "table-zoom" => {
            w.set_table_scale(1.3);
            w.set_status_fields(status("表 130%"));
        }
        _ => {
            let (px, start) = (420.0f32, 2.0f32);
            let (blocks, wave) = timeline(px, start);
            w.set_blocks(ModelRc::new(VecModel::from(blocks)));
            w.set_wave(ModelRc::new(VecModel::from(wave)));
            w.set_tick_w(px * 0.4);
            w.set_ticks(sv(&[
                "00:02.0", "00:02.4", "00:02.8", "00:03.2", "00:03.6", "00:04.0", "00:04.4",
                "00:04.8", "00:05.2",
            ]));
            w.set_playhead_x((3.12 - start) * px);
            w.set_zoom_range("3.2 s".into());
            w.set_zoom_toast("顯示 3.2 秒（Ctrl＋滾輪）".into());
            w.set_status_fields(status("表 100%"));
        }
    }
    Some(w)
}

/// 選項「檢視」頁的樣稿（人體工學草稿；只畫中文）。
#[must_use]
pub fn ergo_settings() -> Option<crate::BpErgoSettings> {
    let w = crate::BpErgoSettings::new().ok()?;
    w.set_pages(sv(&[
        "一般",
        "檢視",
        "編輯",
        "打點",
        "輸出",
        "慣例",
        "快捷鍵",
        "進階",
    ]));
    w.set_t(sv(&[
        "預覽",
        "位置",
        "右側（預設）",
        "上方",
        "收起",
        "外觀",
        "跟隨桌面歌詞",
        "獨立設定",
        "大小",
        "符合預覽框",
        "固定比例",
        "從桌面歌詞複製…",
        "把桌面歌詞目前的外觀複製成獨立設定的起點；之後兩邊各改各的。外觀另有「精簡條」（目前這一行＋下一行）。",
        "編輯畫面",
        "歌詞表的字級",
        "密度",
        "精簡",
        "標準",
        "寬鬆",
        "時間軸",
        "滾輪（不加修飾鍵）",
        "上下捲動（預設）",
        "跟隨播放頭",
        "翻頁",
        "Ctrl＋滾輪",
        "以游標為中心縮放時間刻度",
        "這些設定也可以直接在畫面上調：游標所在的那一區按 Ctrl＋滾輪；鍵盤 Ctrl+=／Ctrl+-／Ctrl+0 作用在有焦點的那一區。",
        "滾輪另有「左右捲動」「縮放」。跟隨另有「置中」「不跟隨」；手動捲動後先暫停跟隨，按播放或 3 秒沒動作後回復。",
    ]));
    Some(w)
}

/// 「我的讀音表」管理對話框（auto-reading §2.4、§5 第 4 條；只畫中文）。寫法與讀音是常見的當て字例子，不是你的歌詞。
#[must_use]
pub fn reading_table() -> Option<crate::BpReadingTable> {
    let w = crate::BpReadingTable::new().ok()?;
    w.set_t(sv(&[
        "搜尋寫法或讀音…",
        "來源",
        "全部",
        "128 筆（上限 20,000）",
        "寫法",
        "讀音",
        "來源",
        "使用於",
        "上次使用",
        "此處的變更會立即儲存，與選項的確定／取消無關。您在讀音自動推測的預覽中修改過的讀音，或從候選中選取第一個以外的讀音，會記錄於此，所有歌曲共用；在其他歌曲中會排在候選第一位，預設不勾選，同一首則直接套用。",
        "新增…",
        "編輯…",
        "刪除",
        "匯入…",
        "匯出…",
        "關閉",
    ]));
    let row =
        |a: &str, b: &str, how: &str, used: &str, last: &str, sel: bool| crate::BpReadingRow {
            surface: a.into(),
            reading: b.into(),
            how: how.into(),
            used: used.into(),
            last: last.into(),
            selected: sel,
        };
    w.set_rows(ModelRc::new(VecModel::from(vec![
        row("宇宙", "そら", "您修改的", "4 首", "2000-01-28", false),
        row("運命", "さだめ", "您修改的", "3 首", "2000-01-27", true),
        row("本気", "まじ", "您修改的", "2 首", "2000-01-25", false),
        row("瞬間", "とき", "您修改的", "2 首", "2000-01-21", false),
        row(
            "明日",
            "あす",
            "從候選中選取的",
            "2 首",
            "2000-01-20",
            false,
        ),
        row("地球", "ほし", "您修改的", "1 首", "2000-01-18", false),
        row(
            "永遠",
            "とわ",
            "從候選中選取的",
            "1 首",
            "2000-01-12",
            false,
        ),
        row("未来", "あす", "您修改的", "1 首", "2000-01-09", false),
        row("強敵", "とも", "匯入的", "—", "2000-01-02", false),
        row("約束", "やくそく", "您新增的", "—", "2000-01-01", false),
    ])));
    Some(w)
}

/// 字型管理庫（docs/design/font-library.md §3；只畫中文）。字型家族名稱是一般的字型名，樣本句是合成的。
#[must_use]
pub fn font_library() -> Option<crate::BpFontLibrary> {
    let w = crate::BpFontLibrary::new().ok()?;
    w.set_t(sv(&[
        "搜尋字型家族…",
        "來源",
        "全部",
        "文字系統",
        "只看使用中",
        "字型家族",
        "來源",
        "字重",
        "文字系統",
        "狀態",
        "預覽（目前的掃光樣式）",
        "使用者字型資料夾：%LOCALAPPDATA%\\Karastella\\fonts（Android：App 資料夾的 fonts）。程式僅讀取、不修改；「加入字型…」會將您選取的檔案複製至此。",
        "加入字型…",
        "開啟資料夾",
        "停用",
        "改用這一份",
        "重新掃描",
        "關閉",
    ]));
    let row =
        |f: &str, src: &str, wt: &str, sc: &str, st: &str, tone: i32, sel: bool| crate::BpFontRow {
            family: f.into(),
            source: src.into(),
            weights: wt.into(),
            scripts: sc.into(),
            state: st.into(),
            tone,
            selected: sel,
        };
    w.set_rows(ModelRc::new(VecModel::from(vec![
        row(
            "尙古明體",
            "程式附的",
            "400–900",
            "中・拉丁",
            "使用中（中文）",
            1,
            false,
        ),
        row(
            "源樣明體 2 PJP",
            "程式附的",
            "400・500・900",
            "日・中・拉丁",
            "使用中（日文）",
            1,
            true,
        ),
        row(
            "思源宋體 K",
            "程式附的",
            "400・500・900",
            "韓・拉丁",
            "使用中（韓文）",
            1,
            false,
        ),
        row("我的手寫體", "您的資料夾", "400", "中・拉丁", "", 0, false),
        row(
            "源樣明體 2 PJP",
            "您的資料夾",
            "400–900",
            "日・中・拉丁",
            "已被「程式附的」覆蓋",
            2,
            false,
        ),
        row(
            "Noto Sans CJK JP",
            "系統",
            "100–900",
            "日・中・韓・拉丁",
            "",
            0,
            false,
        ),
        row("Yu Gothic", "系統", "300–700", "日・拉丁", "", 0, false),
        row(
            "壞掉的字型.ttf",
            "您的資料夾",
            "—",
            "—",
            "無法讀取（略過）",
            3,
            false,
        ),
        row(
            "巨大的字型.ttc",
            "額外資料夾",
            "—",
            "—",
            "略過：超過 64 MB",
            2,
            false,
        ),
    ])));
    w.set_sample_ruby("あさ　　ひかり　　まど".into());
    w.set_sample1("朝の光が窓に届く".into());
    w.set_sample2("静かな部屋で".into());
    w.set_sample3("Morning light 2026".into());
    Some(w)
}

/// 內建工作區（studio-ui §1.4；只畫中文）：1＝文字整備、2＝校對。
#[must_use]
pub fn studio_main_ws(ws: i32) -> Option<crate::BpStudioMain> {
    let w = studio_main("zh", false, false, (1440, 900))?;
    w.set_ws(ws);
    w.set_ws_texts(sv(&[
        "文字",
        "套用(A)",
        "捨棄",
        "驗證",
        "原文行",
        "整行假名",
        "嚴重度",
        "位置",
        "訊息",
        "打字時即時對齊：静（しず）｜か｜な｜部屋（へや）｜で——全部對得上，可以套用。",
        "警告",
        "第 2 行",
        "第 4 行",
        "檔頭",
    ]));
    w.set_text_body(
        "朝の光が窓に届く\n静かな部屋で\n白い紙に線を引く\n明日の予定を書き出して\n".into(),
    );
    w.set_kana_line("しずかなへやで".into());
    w.set_vrows(sv(&[
        "此行的單位比切分規則粗：打點時依現有的單位停留（可從右鍵「依規則重切本行…」重新切分）。",
        "這一行還沒有時間：8 個單位都沒有開始時間。",
        "檔案裡沒有 [ar] 演唱者標籤。",
    ]));
    Some(w)
}

/// 預設工作區右欄的分頁（只畫中文）：1＝讀音、2＝翻譯、3＝驗證（380 寬時怎麼排）。
#[must_use]
pub fn studio_main_tab(tab: i32) -> Option<crate::BpStudioMain> {
    let w = studio_main_ws(0)?;
    w.set_side_tab(tab);
    w.set_tab_texts(sv(&[
        "套用(A)",
        "輸入ルビ…",
        "自動對齊假名",
        "假名行時間…",
        "軌：",
        "翻譯 1",
        "行",
        "主歌詞",
        "翻譯 1",
        "跳至目前問題",
        "快速修正",
        "複製",
        "略過這一項",
        "静（しず）｜か｜な｜部屋（へや）｜で",
        "打字時即時對齊——全部對得上，按「套用」或 Enter 寫進這一行。",
    ]));
    w.set_tr_num(sv(&["1", "2", "3", "4", "未配對"]));
    w.set_tr_main(sv(&[
        "朝の光が窓に届く",
        "静かな部屋で",
        "白い紙に線を引く",
        "明日の予定を書き出して",
        "",
    ]));
    w.set_tr_text(sv(&[
        "晨光照到窗邊",
        "在安靜的房間裡",
        "在白紙上畫線",
        "",
        "（多出來的一行翻譯）",
    ]));
    Some(w)
}

/// 藍圖試玩版（可以實際操作的藍圖；`blueprint_play` 執行檔）：主視窗藍圖（只畫中文），右欄分頁可以點，
/// 右下角的試玩列切預覽位置、工作區、深淺色。`note`＝這一版要你看的待決題號（顯示在試玩列上）。
#[must_use]
pub fn studio_main_play(note: &str) -> Option<crate::BpStudioMain> {
    let w = studio_main_tab(0)?;
    w.set_play(true);
    w.set_play_note(note.into());
    Some(w)
}

/// 藍圖：開檔時的辨識結果的樣本（中文；同 Qt 版 test_recognition 的 TEXT：三行分到翻譯 1）。
/// 出圖與試玩版共用；按鈕只關掉視窗，沒有接功能。
#[must_use]
pub fn recog_results_sample() -> Option<crate::StudioRecogDialog> {
    use slint::ComponentHandle;
    let d = crate::StudioRecogDialog::new().ok()?;
    let r = |x: &str| crate::studio_transform::plain(crate::tc("Recognition", "", x));
    let row = |level: i32, line: String, text: &str, note: String, state: String| crate::RecogRow {
        level,
        line: line.into(),
        text: text.into(),
        note: note.into(),
        state: state.into(),
        checked: false,
        enabled: true,
        options: ModelRc::default(),
        option_index: 0,
        jump: level == 2,
        check_too: false,
        tip: slint::SharedString::default(),
        ..Default::default()
    };
    let to = r("分到「{0}」").replace("{0}", "翻譯 1");
    let mut rows = vec![
        row(
            0,
            format!("{}（3）", r("分到哪條軌的行")),
            "",
            String::new(),
            String::new(),
        ),
        row(1, to.clone(), "", String::new(), String::new()),
    ];
    for (n, t) in [("1", "看見大海"), ("2", "攀登高山"), ("3", "天空很藍")] {
        rows.push(row(2, n.into(), t, to.clone(), r("依辨識結果")));
    }
    d.set_rows(ModelRc::new(VecModel::from(rows)));
    d.set_text(crate::RecogText {
        title: r("開檔時的辨識結果").into(),
        summary: r("勾選的項目即為已還原：勾選＝還原為讀入時的狀態，取消勾選已還原的項目＝依開檔時的結果重新套用。涉及同一行的項目將一併還原。之後已修改的項目無法還原。").into(),
        hint: r("↑↓ 移動　Enter 跳至位置　Space 切換勾選　Menu 鍵：更多\n套用後可用 Ctrl+Z 復原").into(),
        cancel: r("關閉").into(),
        apply: r("套用（還原 {0} 項、重新套用 {1} 項）(&A)")
            .replace("{0}", "0")
            .replace("{1}", "0")
            .into(),
        headers: ModelRc::new(VecModel::from(
            ["行", "文字", "說明", "狀態"].map(|h| SharedString::from(r(h))).to_vec(),
        )),
    });
    d.set_no_split_text(r("此曲不自動分軌(&N)").into());
    d.set_no_split_shown(true);
    d.set_can_apply(false);
    let w = d.as_weak();
    d.on_cancel(move || {
        if let Some(d) = w.upgrade() {
            let _ = d.hide();
        }
    });
    Some(d)
}

/// 藍圖：依慣例辨識的預覽（Qt 版 ResultsDialog 的 preview；和 Qt 版同一組樣本：
/// 開檔時的辨識一鍵還原之後再依慣例辨識）。沿用辨識結果對話框，只換字與勾選；預設全勾、狀態「套用」。
#[must_use]
pub fn convention_preview_sample() -> Option<crate::StudioRecogDialog> {
    use slint::Model;
    let d = recog_results_sample()?;
    let r = |x: &str| crate::studio_transform::plain(crate::tc("Recognition", "", x));
    let lines = ["2", "4", "6"];
    let mut k = 0;
    let rows: Vec<crate::RecogRow> = d
        .get_rows()
        .iter()
        .map(|mut x| {
            x.checked = true;
            if x.level == 2 {
                x.line = lines.get(k).copied().unwrap_or("").into();
                x.state = r("套用").into();
                k += 1;
            }
            x
        })
        .collect();
    d.set_rows(ModelRc::new(VecModel::from(rows)));
    let mut t = d.get_text();
    t.title = r("依慣例辨識目前歌詞（預覽）").into();
    t.summary = r("勾選的項目將會套用：取消勾選的項目不套用（涉及同一行的項目一併處理）。既有的翻譯、羅馬字軌視為成立的欄。").into();
    t.apply = r("套用（{0} 項）(&A)").replace("{0}", "3").into();
    d.set_text(t);
    d.set_no_split_shown(false);
    d.set_can_apply(true);
    Some(d)
}

/// 藍圖（讀音自動推測，docs/design/auto-reading.md §2.2）：沿用辨識結果對話框——照把握分三區，每一列有勾選（＝要填）
/// 與讀音的下拉（候選），把握高的預設勾。樣本是合成的單字（不是歌詞）。
#[must_use]
pub fn auto_reading_sample() -> Option<crate::StudioRecogDialog> {
    use slint::ComponentHandle;
    let d = crate::StudioRecogDialog::new().ok()?;
    let ss = |v: &[&str]| {
        ModelRc::new(VecModel::from(
            v.iter().map(|x| SharedString::from(*x)).collect::<Vec<_>>(),
        ))
    };
    let section = |text: &str, checked: bool| crate::RecogRow {
        level: 0,
        line: text.into(),
        text: SharedString::new(),
        note: SharedString::new(),
        state: SharedString::new(),
        checked,
        enabled: true,
        options: ModelRc::default(),
        option_index: 0,
        jump: false,
        check_too: false,
        tip: slint::SharedString::default(),
        ..Default::default()
    };
    let item = |line: &str, word: &str, how: &str, cands: &[&str], checked: bool| crate::RecogRow {
        level: 2,
        line: line.into(),
        text: word.into(),
        note: how.into(),
        state: SharedString::new(),
        checked,
        enabled: true,
        options: ss(cands),
        option_index: 0,
        jump: true,
        check_too: true,
        tip: slint::SharedString::default(),
        ..Default::default()
    };
    let rows = vec![
        section("把握高（4）", true),
        item("1", "海", "辭典只有一種讀法", &["うみ"], true),
        item("2", "見（見る）", "辭典只有一種讀法", &["み"], true),
        item("3", "山", "辭典只有一種讀法", &["やま"], true),
        item("4", "星屑", "辭典只有一種讀法", &["ほしくず"], true),
        section(
            "把握中（2）——有多種讀法，或依我的讀音表；請確認後再勾選",
            false,
        ),
        item(
            "5",
            "明日",
            "有 3 種讀法",
            &["あした", "あす", "みょうにち"],
            false,
        ),
        item(
            "6",
            "宇宙",
            "依我的讀音表（取自其他歌曲）",
            &["そら", "うちゅう"],
            false,
        ),
        section("把握低（1）——辭典中沒有，請先填入讀音", false),
        item("7", "煌（煌めき）", "沒有建議", &[], false),
        section("略過（1）——這些行已有讀音；如需補上，請逐行加入", false),
        crate::RecogRow {
            level: 2,
            line: "8".into(),
            text: "（此行已有讀音）".into(),
            note: "加入…".into(),
            state: SharedString::new(),
            checked: false,
            enabled: true,
            options: ModelRc::default(),
            option_index: 0,
            jump: true,
            check_too: false,
            tip: slint::SharedString::default(),
            ..Default::default()
        },
    ];
    d.set_rows(ModelRc::new(VecModel::from(rows)));
    d.set_text(crate::RecogText {
        title: "自動推測讀音（預覽）".into(),
        summary: "將補上 7 份讀音、略過 1 行。勾選的項目將填入讀音；修改過，或從候選中選取第一個以外的讀音，將記錄至「我的讀音表」。補上之後，匯出時 @Ruby 將重新產生。".into(),
        hint: "↑↓ 移動　Enter 跳至該行　Space 切換勾選　F2 修改讀音　Alt+↓ 候選\n套用後可用 Ctrl+Z 復原".into(),
        cancel: "取消".into(),
        apply: "套用（4 項）".into(),
        headers: ModelRc::new(VecModel::from(
            ["行", "漢字塊", "來源", "讀音"].map(SharedString::from).to_vec(),
        )),
    });
    d.set_no_split_shown(false);
    d.set_can_apply(true);
    let w = d.as_weak();
    d.on_cancel(move || {
        if let Some(d) = w.upgrade() {
            let _ = d.hide();
        }
    });
    Some(d)
}

/// 藍圖：指定每組的角色的樣本（中文；三行一組：原文、假名、翻譯）。出圖與試玩版共用；按鈕只關掉視窗。
#[must_use]
pub fn roles_sample() -> Option<crate::StudioRolesDialog> {
    use slint::ComponentHandle;
    let d = crate::StudioRolesDialog::new().ok()?;
    let r = |x: &str| crate::studio_transform::plain(crate::tc("Roles", "", x));
    let ss = |v: Vec<String>| {
        ModelRc::new(VecModel::from(
            v.into_iter().map(SharedString::from).collect::<Vec<_>>(),
        ))
    };
    let groups = [
        ["海を見る", "山に登る", "空が青い"],
        ["うみをみる", "やまにのぼる", "そらがあおい"],
        ["看見大海", "攀登高山", "天空很藍"],
    ];
    let rows: Vec<crate::RolesRow> = groups
        .iter()
        .enumerate()
        .map(|(p, cells)| crate::RolesRow {
            label: r("第 {0} 行").replace("{0}", &(p + 1).to_string()).into(),
            cells: ss(cells.iter().map(|c| (*c).to_string()).collect()),
            role_index: [0, 1, 2][p],
            enabled: p > 0,
        })
        .collect();
    d.set_rows(ModelRc::new(VecModel::from(rows)));
    let mut heads: Vec<String> = (1..=3)
        .map(|k| r("第 {0} 組").replace("{0}", &k.to_string()))
        .collect();
    heads.push(r("角色"));
    d.set_text(crate::RolesText {
        title: r("指定每組的角色").into(),
        intro: r("同時開始的行視為一組（此曲共 {0} 組）。請參照下方前幾組，指定每組第幾行的類別，將套用至整首。")
            .replace("{0}", "3")
            .into(),
        note: r("會先還原開檔時的自動分軌；翻譯、羅馬字、同時歌詞各建一條新的軌。").into(),
        heads: ss(heads),
        roles: ss(
            ["原文（留在主軌）", "假名行", "翻譯", "羅馬字", "同時歌詞"]
                .iter()
                .map(|x| r(x))
                .collect(),
        ),
        apply: r("套用").into(),
        cancel: r("取消").into(),
    });
    for close in [true, false] {
        let w = d.as_weak();
        let f = move || {
            if let Some(d) = w.upgrade() {
                let _ = d.hide();
            }
        };
        if close {
            d.on_cancel(f);
        } else {
            d.on_apply(f);
        }
    }
    Some(d)
}

/// 失敗的顯示（studio-ui §1.7；只畫中文）：1＝音檔遺失、2＝音訊載入失敗、3＝開檔失敗。
#[must_use]
pub fn studio_main_fail(kind: i32) -> Option<crate::BpStudioMain> {
    let w = studio_main("zh", kind == 3, false, (1440, 900))?;
    w.set_fail(kind);
    let (title, detail, buttons): (&str, &str, &[&str]) = match kind {
        1 => (
            "找不到音檔：藍圖樣本.flac",
            "專案記的位置：D:\\Karastella\\藍圖樣本.flac。檔案搬走或改名了的話，重新定位時會用雜湊確認是同一個檔。",
            &["重新定位音訊…"],
        ),
        2 => (
            "音訊載入失敗：藍圖樣本.flac",
            "audio.decode：檔案的第 1,204 個封包壞了，解碼器無法繼續。",
            &["重試", "載入別的音檔…"],
        ),
        _ => (
            "無法開啟：藍圖樣本.lrc",
            "read.limit：檔案大小 96 MiB 超過讀檔上限 64 MiB（可以在選項的「進階」頁調整資源上限）。",
            &["以指定方式重新開啟…", "重試"],
        ),
    };
    w.set_fail_title(title.into());
    w.set_fail_detail(detail.into());
    w.set_fail_buttons(sv(buttons));
    Some(w)
}

/// 主視窗的樣稿：`code`＝介面語言（zh、ja、en）；`empty`＝空狀態；`dark`＝深色；`size`＝視窗大小。
#[must_use]
pub fn studio_main(
    code: &str,
    empty: bool,
    dark: bool,
    size: (u32, u32),
) -> Option<crate::BpStudioMain> {
    let wd = words(code);
    let w = crate::BpStudioMain::new().ok()?;
    w.set_w(size.0 as f32);
    w.set_h(size.1 as f32);
    w.set_empty(empty);
    w.set_dark(dark);
    let tr = |n: u32| format!("{}#{n}", wd.translation);
    let row = |n: &str,
               head: &str,
               u: ModelRc<crate::BpUnit>,
               current: bool,
               selected: bool,
               mark: i32| crate::BpRow {
        number: n.into(),
        mark,
        head: head.into(),
        singer: "—".into(),
        sub: false,
        kind: 0,
        current,
        selected,
        units: u,
    };
    let rows = vec![
        row("1", "00:00.500", units(L1, None, 8), false, false, 0),
        sub(&tr(1), "00:00.500", "晨光照到窗邊"),
        row("2", "00:03.000", units(L2, Some(1), 1), true, true, 0),
        sub(&tr(2), "00:03.000", "在安靜的房間裡"),
        row("3", "00:05.000", units(L3, None, 0), false, false, 0),
        sub(&tr(3), "00:05.000", "在白紙上畫線"),
        row("4", "00:07.500", units(L4, None, 0), false, false, 1),
        sub(&tr(4), "00:07.500", "寫下明天的計畫"),
    ];
    w.set_rows(ModelRc::new(VecModel::from(rows)));
    // 時間軸：1 秒＝168 px、從 0 秒開始
    let (blocks, wave) = timeline(168.0, 0.0);
    w.set_blocks(ModelRc::new(VecModel::from(blocks)));
    w.set_wave(ModelRc::new(VecModel::from(wave)));
    w.set_zoom_bar(true);
    w.set_zoom_texts(sv(&wd.zoom));
    w.set_zoom_range("8.0 s".into());
    w.set_texts(sv(&[
        wd.menubar,
        wd.tap_mode,
        "藍圖樣本.flac",
        wd.prompt,
        wd.view,
        wd.revert,
        wd.cols[0],
        wd.cols[1],
        wd.cols[2],
        wd.cols[3],
        wd.preview,
        if empty { "" } else { wd.selected },
        wd.roles,
        wd.empty_table,
        wd.empty_audio,
        wd.empty_preview,
        wd.empty_props,
    ]));
    w.set_targets(sv(&wd.targets));
    let mut lanes = vec![""];
    lanes.extend(wd.lanes);
    w.set_lanes(sv(&lanes));
    w.set_ticks(sv(&[
        "00:00", "00:01", "00:02", "00:03", "00:04", "00:05", "00:06", "00:07",
    ]));
    w.set_tabs(sv(&wd.tabs));
    w.set_props(sv(&wd.props));
    w.set_prop_values(sv(&["00:03.300", "00:03.500", wd.none, "—", "—"]));
    let file = if empty { "—" } else { "藍圖樣本.lrc ●" };
    if empty {
        // 沒有文件：不在打點、沒有診斷
        w.set_status_fields(sv(&[file, wd.workdir, "A2", wd.calib]));
    } else {
        w.set_status_fields(sv(&[
            file, wd.workdir, "A2", wd.calib, wd.diag, wd.table, wd.tapping,
        ]));
    }
    // 預覽：目前這一行（「静」唱過）、翻譯、下一行，帶ルビ
    let seg = |v: &[(&str, &str, bool)]| {
        ModelRc::new(VecModel::from(
            v.iter()
                .map(|(b, r, s)| crate::BpSeg {
                    base: (*b).into(),
                    ruby: (*r).into(),
                    sung: *s,
                })
                .collect::<Vec<_>>(),
        ))
    };
    w.set_pv_l1(seg(&[
        ("静", "しず", true),
        ("かな", "", false),
        ("部屋", "へや", false),
        ("で", "", false),
    ]));
    w.set_pv_l2(seg(&[
        ("白", "しろ", false),
        ("い", "", false),
        ("紙", "かみ", false),
        ("に", "", false),
        ("線", "せん", false),
        ("を", "", false),
        ("引", "ひ", false),
        ("く", "", false),
    ]));
    w.set_pv_tr("在安靜的房間裡".into());
    w.set_preview_line1("静かな部屋で".into());
    w.set_preview_line1_sung("静か".into());
    w.set_preview_line2("白い紙に線を引く".into());
    Some(w)
}

/// 檢視設定變化的主視窗樣稿：`whitespace`＝空白可視化
/// （第 4 行換成有半形空白的英文單位，和 Qt 版樣本同一行）、`seconds`＝傳輸列的時間寫成秒數、`columns`＝歌詞表的行頭時間、演唱者兩欄都關。
pub fn studio_main_view_options(which: &str) -> Option<crate::BpStudioMain> {
    use slint::Model;
    let w = studio_main("zh", false, false, (1440, 900))?;
    match which {
        "whitespace" => {
            let rows: Vec<crate::BpRow> = w.get_rows().iter().collect();
            let rows: Vec<crate::BpRow> = rows
                .into_iter()
                .map(|mut r| {
                    if r.number == "4" {
                        r.mark = 0;
                        r.units = units(
                            &[
                                ("", "Good ", 7.5),
                                ("", "morning, ", 8.0),
                                ("", "blue ", 8.6),
                                ("", "sky", 9.0),
                            ],
                            None,
                            0,
                        );
                    }
                    if r.number.ends_with("#4") {
                        r.units = units(&[("", "早安，藍天", -1.0)], None, 0);
                    }
                    r
                })
                .collect();
            w.set_rows(ModelRc::new(VecModel::from(rows)));
            w.set_ws_marks(true);
        }
        "seconds" => w.set_clock("3.120 / 264.441".into()),
        "columns" => {
            w.set_col_head(false);
            w.set_col_singer(false);
        }
        _ => {}
    }
    Some(w)
}

/// 「特殊貼上（只貼時間）」選平移方式的樣稿（Qt 版 `ModeDialog`，複製了 3 個單位、有音訊）。
pub fn paste_times_sample() -> Option<crate::BpPasteTimes> {
    let t = |s: &str| crate::tc("TimeClip", "", s);
    let d = crate::BpPasteTimes::new().ok()?;
    d.set_window_title(t("特殊貼上（只貼時間）").into());
    d.set_note("已複製 3 個單位的時間。相同的字才貼，對不上的不動。".into());
    d.set_modes(sv(&[
        "平移到目標第一個字原本的時間",
        "平移到播放頭",
        "依原本的時間",
    ]));
    d.set_ok_text(crate::tc("Options", "", "確定").into());
    d.set_cancel_text(crate::tc("Options", "", "取消").into());
    Some(d)
}

/// （time-clipboard §5）：特殊貼上的新版面（Qt 版 `timeclip.py` 的 ModeDialog 做好的樣子）——
/// 說明、貼法兩項、平移四項（細節寫選取的那一站與時間；沒有音訊時播放頭那一項停用）、試算…、取消。樣本和 Qt 版實際畫面同一組數字。
pub fn paste_times_65_sample() -> Option<crate::BpPasteTimes65> {
    let d = crate::BpPasteTimes65::new().ok()?;
    let c = |text: &str, detail: &str, checked: bool, enabled: bool| crate::BpChoice {
        text: text.into(),
        detail: detail.into(),
        checked,
        enabled,
    };
    d.set_window_title("特殊貼上（只貼時間）".into());
    d.set_note("已複製 3 行、21 個單位的時間。".into());
    d.set_how_title("貼法".into());
    d.set_hows(ModelRc::new(VecModel::from(vec![
        c("依相同的字", "僅貼上相同的字，不同的字不變更", true, true),
        c(
            "依順序",
            "不比對文字，逐站對應（行頭、每個字的開始、行尾）",
            false,
            true,
        ),
    ])));
    d.set_shift_title("平移".into());
    d.set_shifts(ModelRc::new(VecModel::from(vec![
        c("對齊選取的字原本的時間", "選取：行頭 00:12.000", true, true),
        c(
            "每一行對齊目標行原本的行頭",
            "沒有時間的行依上一行",
            false,
            true,
        ),
        c("平移到播放頭", "（沒有載入音訊）", false, false),
        c("依原本的時間", "", false, true),
    ])));
    d.set_ok_text("試算…".into());
    d.set_cancel_text(crate::tc("Options", "", "取消").into());
    Some(d)
}

/// 一個都沒對上——不開預覽，說明＋預設「照順序貼」（Qt 版的 QMessageBox；Rust 版用自己的小對話框，按鈕字才寫得了）。
pub fn no_match_sample() -> Option<crate::BpNoMatch> {
    let d = crate::BpNoMatch::new().ok()?;
    d.set_window_title("特殊貼上（只貼時間）".into());
    d.set_body(
        "沒有相同的字可以貼。\n\n複製的內容為「朝の光が窓に届く…」（1 行、8 個單位），\n目標自第 4 行「Good mor…」起沒有相同的文字。\n\n要改為依順序貼上（不比對文字，逐站對應）嗎？"
            .into(),
    );
    d.set_ok_text("依順序貼上".into());
    d.set_cancel_text(crate::tc("Options", "", "取消").into());
    Some(d)
}

/// 貼上時間的主視窗樣稿：`single`＝只複製一站、直接寫上去（狀態列說明、Ctrl+Z 復原，PV-472）；
/// `multi`＝不連續的多段選取（第 1 行、第 3 行兩段：歌詞表與時間軸都畫選取色，狀態列寫段數與行，PV-474）。
pub fn studio_main_timeclip(which: &str) -> Option<crate::BpStudioMain> {
    use slint::Model;
    let w = studio_main("zh", false, false, (1440, 900))?;
    let mut texts: Vec<SharedString> = w.get_texts().iter().collect();
    match which {
        "single" => {
            // 選到第 2 行的「か」：寫成它的開始（Qt 版 station_text 的「「字」的開始」）
            texts[11] = "「か」的開始 ← 00:03.250（Ctrl+Z 復原）".into();
            // 寫上去之後表格裡那一格、屬性的「開始」也是新的時間
            let mut props: Vec<SharedString> = w.get_prop_values().iter().collect();
            props[0] = "00:03.250".into();
            w.set_prop_values(ModelRc::new(VecModel::from(props)));
            let rows: Vec<crate::BpRow> = w
                .get_rows()
                .iter()
                .map(|mut r| {
                    if r.number == "2" {
                        let us: Vec<crate::BpUnit> = r
                            .units
                            .iter()
                            .map(|mut u| {
                                if u.text == "か" {
                                    u.time = "00:03.250".into();
                                }
                                u
                            })
                            .collect();
                        r.units = ModelRc::new(VecModel::from(us));
                    }
                    r
                })
                .collect();
            w.set_rows(ModelRc::new(VecModel::from(rows)));
        }
        "multi" => {
            let rows: Vec<crate::BpRow> = w
                .get_rows()
                .iter()
                .map(|mut r| {
                    let on = r.number == "1" || r.number == "3";
                    r.current = false;
                    r.selected = on;
                    let us: Vec<crate::BpUnit> = r
                        .units
                        .iter()
                        .map(|mut u| {
                            u.selected = on;
                            u
                        })
                        .collect();
                    r.units = ModelRc::new(VecModel::from(us));
                    r
                })
                .collect();
            w.set_rows(ModelRc::new(VecModel::from(rows)));
            // 時間軸：第 1 行（0.5～2.7 秒）與第 3 行（5.0～7.1 秒）的方塊都畫選取色
            let blocks: Vec<crate::BpBlock> = w
                .get_blocks()
                .iter()
                .map(|mut b| {
                    let sec = b.x / 168.0;
                    b.selected =
                        b.lane == 0 && ((0.5..2.7).contains(&sec) || (5.0..7.1).contains(&sec));
                    b
                })
                .collect();
            w.set_blocks(ModelRc::new(VecModel::from(blocks)));
            // 波形上也畫兩段的範圍（和 Qt 版相同：各段在時間軸上也畫範圍）；這張不畫 A-B 循環區
            let range = |s: f32, e: f32| crate::BpBlock {
                x: s * 168.0,
                w: (e - s) * 168.0,
                text: SharedString::new(),
                lane: 0,
                selected: true,
            };
            w.set_ab_loop(false);
            w.set_sel_ranges(ModelRc::new(VecModel::from(vec![
                range(0.5, 2.7),
                range(5.0, 7.1),
            ])));
            texts[11] =
                "選取 2 段，共 2 行（第 1、3 行；Ctrl＋點選加或取消一段、Esc 回到一段）".into();
        }
        _ => {}
    }
    w.set_texts(ModelRc::new(VecModel::from(texts)));
    Some(w)
}

/// 「設定時間…」沿用名稱對話框（`StudioNameDialog`，Qt 版 `QInputDialog.getText`），只換字；值是選到那一站的時間。
pub fn set_time_sample() -> Option<crate::StudioNameDialog> {
    let d = crate::StudioNameDialog::new().ok()?;
    d.set_window_title(crate::tc("Editing", "", "設定時間").into());
    d.set_label(crate::tc("Editing", "", "時間（例：01:23.456）：").into());
    d.set_value("00:03.300".into());
    d.set_ok_text(crate::tc("Options", "", "確定").into());
    d.set_cancel_text(crate::tc("Options", "", "取消").into());
    Some(d)
}

/// 藍圖：管理演唱者的自動配色（和 Qt 版同一組樣本並排）。
/// `auto` 為 false 是現在的樣子（沒指定顏色的色塊只畫框）；true 是提案：色塊照核心 `Resolved::build` 的結果塗、
/// 用量後面寫顏色從哪來（這裡的顏色與第幾色是照核心預設手算的假資料，正式版從核心拿）。
pub fn singers_sample(auto: bool) -> Option<crate::StudioSingersDialog> {
    singers_sample_with(auto, false)
}

/// Rust 版慣用輸出設定的藍圖（Qt 版 做好，這是 Rust 版的第 ② 步，還沒確認）：
/// 匯出對話框——預設組多「慣用輸出設定」、旁邊「儲存為慣用設定…」、下面一句帶入順序；樣本是「上次匯出過 SRT、CRLF」之後再開。
pub fn export_habit_sample() -> Option<crate::StudioExportDialog> {
    let d = crate::StudioExportDialog::new().ok()?;
    crate::studio_export::dialog_texts(&d);
    // 選單路徑的「▸」換成「›」：Rust 版畫面的字型常沒有 ▸（同 settings_ui::glyph_safe）
    let e = |s: &str| crate::tc("Export", "", s).replace('▸', "›");
    let vm = |v: Vec<String>| {
        slint::ModelRc::new(slint::VecModel::from(
            v.into_iter()
                .map(slint::SharedString::from)
                .collect::<Vec<_>>(),
        ))
    };
    // 預設組（含「慣用輸出設定」）、儲存鈕、帶入順序：dialog_texts 放的（正式版同一份）
    d.set_path("D:\\Karastella\\01 Song.srt".into());
    d.set_encodings(vm(vec!["utf-8".into(), "shift_jis".into(), "big5".into()]));
    // SRT（第 5 項）、CRLF（第 2 項）：上次匯出的選擇
    d.set_format_index(4);
    d.set_newline_index(1);
    d.set_reading_index(3);
    d.set_tracks_enabled(true);
    let (c, dt) = crate::studio_export::extra_rows(
        "srt",
        false,
        ("none", "inline"),
        &std::collections::BTreeMap::new(),
    );
    d.set_extras_content(slint::ModelRc::new(slint::VecModel::from(c)));
    d.set_extras_details(slint::ModelRc::new(slint::VecModel::from(dt)));
    d.set_can_export(true);
    d.set_summary(e("沒有會失去的資訊。").into());
    Some(d)
}

/// 同上：按「儲存為慣用設定…」時列出會改的項目（用軌的確認框；預設按鈕是取消）。
pub fn export_store_confirm_sample() -> Option<crate::StudioTrackDeleteDialog> {
    let d = crate::StudioTrackDeleteDialog::new().ok()?;
    // 選單路徑的「▸」換成「›」：Rust 版畫面的字型常沒有 ▸（同 settings_ui::glyph_safe）
    let e = |s: &str| crate::tc("Export", "", s).replace('▸', "›");
    d.set_text(crate::TrackDeleteText {
        title: e("儲存為慣用設定").into(),
        cancel: crate::studio_transform::plain(crate::tc("Document", "", "取消")).into(),
    });
    let item = |a: &str, b: &str, c: &str| {
        e("{0}：{1} → {2}")
            .replace("{0}", a)
            .replace("{1}", b)
            .replace("{2}", c)
    };
    d.set_message(
        format!(
            "{}\n\n{}\n　{}\n　{}\n\n{}",
            e("將這次的選擇儲存為慣用輸出設定（工具 ▸ 選項 ▸ 輸出）。之後新開的歌曲，以及沒有上次匯出紀錄的專案，都會以此為起點。"),
            e("將變更的項目："),
            item("格式", "A2 LRC", "SRT"),
            item("換行", "LF", "CRLF"),
            e("僅儲存此格式使用的項目；其他格式專用的設定不變。已記住上次匯出選擇的專案不受影響。"),
        )
        .into(),
    );
    d.set_ok(crate::studio_transform::plain(e("儲存(&S)")).into());
    Some(d)
}

/// 同上：選項「輸出」頁——頁首說明、左下角兩顆還原。
pub fn options_reset_sample() -> Option<std::rc::Rc<crate::studio_options::Dialog>> {
    let d = crate::studio_options::sample("output")?;
    let o = |s: &str| crate::tc("Options", "", s);
    d.dlg.set_reset_page(o("還原這一頁的預設值").into());
    d.dlg.set_reset_all(o("全部還原…").into());
    Some(d)
}

/// 同上：頁首的說明（顯示之後才加：換頁時清單會重建）。
pub fn output_page_note(d: &crate::studio_options::Dialog) {
    use slint::Model;
    let rows = d.dlg.get_rows();
    let mut v: Vec<crate::OptionField> = (0..rows.row_count())
        .filter_map(|i| rows.row_data(i))
        .collect();
    let Some(mut note) = v.first().cloned() else {
        return;
    };
    note.idx = -1;
    note.kind = 3;
    note.indent = false;
    note.scope = 0;
    note.label = "".into();
    note.text = crate::tc(
        "Options",
        "",
        "此頁為「慣用輸出設定」，即匯出時的起點（此專案上次匯出的選擇與原檔的寫法優先）。它不是程式的出廠預設值；若要恢復出廠值，請按左下角的「還原這一頁的預設值」。",
    )
    .into();
    v.insert(0, note);
    d.dlg
        .set_rows(slint::ModelRc::new(slint::VecModel::from(v)));
}

/// 同上：按「還原這一頁的預設值」時先問（只改在畫面上，按確定或套用才存）。
pub fn options_reset_confirm_sample() -> Option<crate::StudioTrackDeleteDialog> {
    let d = crate::StudioTrackDeleteDialog::new().ok()?;
    let o = |s: &str| crate::tc("Options", "", s);
    d.set_text(crate::TrackDeleteText {
        title: o("還原這一頁的預設值").into(),
        cancel: o("取消").into(),
    });
    d.set_message(
        format!(
            "{}\n\n{}",
            o("將「{0}」頁的 {1} 個項目還原為出廠預設值。").replace("{0}", &o("輸出")).replace("{1}", "2"),
            o("變更會先顯示在畫面上，按「確定」或「套用」後才會儲存；按「取消」則不會變更。其他頁面與「只用在本專案」的設定不受影響。"),
        )
        .into(),
    );
    d.set_ok(crate::studio_transform::plain(o("還原(&R)")).into());
    Some(d)
}

/// Rust 版「工具 ▸ 擴充外掛…」的藍圖（和 Qt 版並排）。
/// 外掛資料和 Qt 版出圖同一份合成樣本（兩個範例外掛、這次暫停、已停用、重複而略過）。
pub fn plugins_sample() -> Option<crate::StudioPluginsDialog> {
    let d = crate::StudioPluginsDialog::new().ok()?;
    let p = |s: &str| crate::studio_transform::plain(crate::tc("Plugins", "", s));
    d.set_text(crate::PluginsText {
        title: p("擴充外掛").into(),
        list: p("外掛(&G)：").into(),
        h_name: p("名稱").into(),
        h_formats: p("格式").into(),
        h_version: p("版本").into(),
        h_state: p("狀態").into(),
        h_folder: p("所在位置").into(),
        toggle: p("停用(&S)").into(),
        retry: p("重試(&T)").into(),
        open: p("開啟所在資料夾(&O)").into(),
        paths: p("搜尋路徑(&P)（排在前面的優先；相對路徑以程式資料夾為基準）：").into(),
        add: p("新增…(&A)").into(),
        remove: p("移除(&R)").into(),
        up: p("上移(&U)").into(),
        down: p("下移(&D)").into(),
        close: p("關閉").into(),
        copy: p("複製資訊(&C)").into(),
    });
    let fmt = |name: &str, how: &str| p("{0}（{1}）").replace("{0}", name).replace("{1}", &p(how));
    let row = |name: &str, formats: String, version: &str, state: String, folder: &str| {
        crate::PluginRow {
            name: name.into(),
            formats: formats.into(),
            version: version.into(),
            state: state.into(),
            folder: folder.into(),
        }
    };
    let rows = vec![
        row(
            "Example lyrics (Rust)",
            fmt("Example lyrics", "讀寫"),
            "0.1.0",
            p("已載入"),
            "D:\\Karastella\\extensions\\example-rust",
        ),
        row(
            "Example lyrics (C)",
            fmt("Example lyrics", "唯讀"),
            "0.1.0",
            p("可用（尚未使用）"),
            "D:\\Karastella\\extensions\\example-c",
        ),
        row(
            "Sample (slow)",
            fmt("Sample", "讀寫"),
            "0.2.0",
            p("本次暫停（可重試）"),
            "D:\\Karastella\\extensions\\sample-slow",
        ),
        row(
            "Sample (old)",
            fmt("Sample", "僅寫入"),
            "0.0.9",
            p("已停用"),
            "D:\\Karastella\\extensions\\sample-old",
        ),
        row(
            "Example lyrics (Rust)",
            fmt("Example lyrics", "讀寫"),
            "0.1.0",
            p("重複而略過（使用的是 {0}）")
                .replace("{0}", "D:\\Karastella\\extensions\\example-rust"),
            "E:\\Shared\\extensions\\example-rust",
        ),
    ];
    d.set_rows(slint::ModelRc::new(slint::VecModel::from(rows)));
    d.set_current(0);
    d.set_toggle_enabled(true);
    d.set_retry_enabled(false);
    d.set_paths(slint::ModelRc::new(slint::VecModel::from(vec![
        slint::SharedString::from("extensions"),
        slint::SharedString::from("E:\\Shared\\extensions"),
    ])));
    Some(d)
}

/// 做好的管理演唱者（做完再出圖對照）：走真的 `Marks::open_manage`，文件是合成的十行，
/// 演唱者和藍圖同一組——B 唱 4 行、A 3 行、全員 2 行、C 1 行（自己設 #FF5050）、D 未演唱；桌面歌詞設定用內建值。
pub fn singers_impl_sample() -> Option<std::rc::Rc<crate::studio_singers::Marks>> {
    let (marks, _ids) = singers_build()?;
    marks.open_manage();
    Some(marks)
}

/// 做好的「編輯演唱者」（含選色器）：同一份樣本，編輯 C（自己設 #FF5050）。
pub fn singer_edit_sample() -> Option<std::rc::Rc<crate::studio_singers::Marks>> {
    let (marks, ids) = singers_build()?;
    marks.open_edit(ids.get(2).copied());
    Some(marks)
}

/// 管理演唱者的樣本：文件與演唱者（照 `singers_impl_sample` 的說明），回傳 Marks 與每位的 id（A、B、C、全員、D）。
fn singers_build() -> Option<(
    std::rc::Rc<crate::studio_singers::Marks>,
    Vec<karastella_core::ir::Id>,
)> {
    use karastella_core::edit::open::{OpenRequest, open_lyrics};
    use karastella_core::edit::selection::Selection;
    use karastella_core::edit::session::{Session, SingerSpec};
    use karastella_core::ir::SingerKind as K;
    use karastella_core::plugins::host::{Host, NoCalls};
    use std::cell::RefCell;
    use std::rc::Rc;

    let mut text = String::new();
    for i in 0..10 {
        text.push_str(&format!(
            "[00:{:02}.00]<00:{:02}.00>x<00:{:02}.50>\n",
            2 * i + 1,
            2 * i + 1,
            2 * i + 1
        ));
    }
    let bytes = text.into_bytes();
    let calls = NoCalls;
    let host = Host::new(std::iter::empty(), &calls);
    let opened = open_lyrics(
        &host,
        &karastella_core::settings::Settings::default(),
        &OpenRequest {
            bytes: bytes.clone(),
            ext: "lrc".into(),
            ..OpenRequest::default()
        },
    )
    .ok()?;
    let mut s = Session::from_opened(opened, bytes);
    // （名稱, 讀音, 自己設的顏色, 種類, 標在第幾行）
    type Who<'a> = (&'a str, &'a str, Option<&'a str>, K, &'a [usize]);
    let who: [Who; 5] = [
        ("A", "えー", None, K::Person, &[1, 3, 5]),
        ("B", "びー", None, K::Person, &[0, 2, 4, 6]),
        ("C", "", Some("#FF5050"), K::Person, &[7]),
        ("全員", "ぜんいん", None, K::All, &[8, 9]),
        ("D", "", None, K::Person, &[]),
    ];
    let mut ids = Vec::new();
    for (name, reading, color, kind, rows) in who {
        let (id, _) = s
            .add_singer(&SingerSpec {
                name: name.to_string(),
                reading: (!reading.is_empty()).then(|| reading.to_string()),
                color: color.map(str::to_string),
                kind,
            })
            .ok()?;
        ids.push(id);
        for &k in rows {
            let doc = s.document();
            let (t, l) = (doc.tracks[0].id, doc.tracks[0].lines[k].id);
            s.select(Selection {
                line: Some((t, l)),
                ..Selection::default()
            });
            s.toggle_singer(id).ok()?;
        }
    }
    let s = Rc::new(RefCell::new(s));
    let marks = crate::studio_singers::Marks::new(crate::studio_singers::Host {
        with_session: Rc::new(move |f: &mut dyn FnMut(&mut Session)| {
            f(&mut s.borrow_mut());
            true
        }),
        changed: Rc::new(|| {}),
        status: Rc::new(|_m: &str| {}),
        singers: Rc::new(|| karastella_view::shown::singers_from(None)),
    });
    Some((marks, ids))
}

/// 做好的「新增軌」（做完再出圖對照）：走真的 `Tracks::open_add`，文件是合成的兩行（只有主軌）。
pub fn track_add_sample(
    role: karastella_core::ir::TrackRole,
) -> Option<std::rc::Rc<crate::studio_tracks::Tracks>> {
    use karastella_core::edit::open::{OpenRequest, open_lyrics};
    use karastella_core::edit::session::Session;
    use karastella_core::plugins::host::{Host, NoCalls};
    use std::cell::RefCell;
    use std::rc::Rc;

    let bytes = "[00:05.00]<00:05.00>春<00:05.40>の<00:05.70>雨<00:06.20>\n[00:08.00]<00:08.00>白<00:08.40>い<00:08.70>傘<00:09.20>\n"
        .as_bytes()
        .to_vec();
    let calls = NoCalls;
    let host = Host::new(std::iter::empty(), &calls);
    let opened = open_lyrics(
        &host,
        &karastella_core::settings::Settings::default(),
        &OpenRequest {
            bytes: bytes.clone(),
            ext: "lrc".into(),
            ..OpenRequest::default()
        },
    )
    .ok()?;
    let s = Rc::new(RefCell::new(Session::from_opened(opened, bytes)));
    let tracks = crate::studio_tracks::Tracks::new(crate::studio_tracks::Host {
        with_session: Rc::new(move |f: &mut dyn FnMut(&mut Session)| {
            f(&mut s.borrow_mut());
            true
        }),
        tapping: Rc::new(|| false),
        changed: Rc::new(|| {}),
        status: Rc::new(|_m: &str| {}),
        keep_impact: Rc::new(|_d| {}),
        panel_track: Rc::new(|| None),
    });
    tracks.open_add(role);
    Some(tracks)
}

/// 做好的「軌設定」「刪除目前軌」（完成後和藍圖對照）：合成的四組同時間的行（日文＋英文），開檔時照慣例分出翻譯軌；
/// 目前軌＝那條翻譯軌（照「翻譯」面板選的軌的那條路）。`what`：0 軌設定、1 刪除確認、2 配對到行（選取＝翻譯軌第二行）。
pub fn track_current_sample(what: u8) -> Option<std::rc::Rc<crate::studio_tracks::Tracks>> {
    use karastella_core::edit::open::{OpenRequest, open_lyrics};
    use karastella_core::edit::selection::Selection;
    use karastella_core::edit::session::{Session, TrackSpec};
    use karastella_core::ir::TrackRole;
    use karastella_core::plugins::host::{Host, NoCalls};
    use std::cell::RefCell;
    use std::rc::Rc;

    let bytes = "[00:05.00]<00:05.00>春<00:05.40>の<00:05.70>雨<00:06.20>\n[00:05.00]Spring rain\n\
                 [00:08.00]<00:08.00>白<00:08.40>い<00:08.70>傘<00:09.20>\n[00:08.00]A white umbrella\n\
                 [00:11.00]<00:11.00>花<00:11.40>が<00:11.70>咲<00:12.20>く\n[00:11.00]Flowers bloom\n\
                 [00:14.00]<00:14.00>遠<00:14.40>く<00:14.70>で<00:15.20>\n[00:14.00]Far away\n"
        .as_bytes()
        .to_vec();
    let calls = NoCalls;
    let host = Host::new(std::iter::empty(), &calls);
    let opened = open_lyrics(
        &host,
        &karastella_core::settings::Settings::default(),
        &OpenRequest {
            bytes: bytes.clone(),
            ext: "lrc".into(),
            ..OpenRequest::default()
        },
    )
    .ok()?;
    let mut s = Session::from_opened(opened, bytes);
    let find = |s: &Session| {
        s.document()
            .tracks
            .iter()
            .find(|t| t.role == TrackRole::Translation)
            .map(|t| (t.id, t.lines.len()))
    };
    if find(&s).is_none() {
        s.add_track(&TrackSpec {
            role: TrackRole::Translation,
            name: None,
            lang: None,
            scheme: None,
            default_part: None,
            order: None,
        })
        .ok()?;
    }
    let (tid, n) = find(&s)?;
    if what == 2 {
        let line = s
            .document()
            .tracks
            .iter()
            .find(|t| t.id == tid)
            .and_then(|t| t.lines.get(1))
            .map(|l| l.id)?;
        s.select(Selection {
            line: Some((tid, line)),
            ..Selection::default()
        });
    }
    println!(
        "軌的樣本：翻譯軌 {n} 行、共 {} 條軌",
        s.document().tracks.len()
    );
    let s = Rc::new(RefCell::new(s));
    let tracks = crate::studio_tracks::Tracks::new(crate::studio_tracks::Host {
        with_session: Rc::new(move |f: &mut dyn FnMut(&mut Session)| {
            f(&mut s.borrow_mut());
            true
        }),
        tapping: Rc::new(|| false),
        changed: Rc::new(|| {}),
        status: Rc::new(|m: &str| println!("軌的樣本：{m}")),
        keep_impact: Rc::new(|_d| {}),
        panel_track: Rc::new(move || Some(tid)),
    });
    match what {
        0 => tracks.open_settings(),
        1 => tracks.open_delete(),
        _ => tracks.open_pair(),
    }
    Some(tracks)
}

/// 做好的「輸入整行假名」「輸入ルビ」（完成後和藍圖對照）：合成的一行「春の雨が街を濡らす」，ルビ已有「春＝はる」「雨＝あめ」。
/// `ruby`＝開輸入ルビ（選取＝第 3 個單位「雨」），否則開輸入整行假名（選取＝那一行）。
pub fn reading_sample(ruby: bool) -> Option<std::rc::Rc<crate::studio_reading::Reading>> {
    use karastella_core::edit::open::{OpenRequest, open_lyrics};
    use karastella_core::edit::selection::{Selection, Station};
    use karastella_core::edit::session::Session;
    use karastella_core::plugins::host::{Host, NoCalls};
    use std::cell::RefCell;
    use std::rc::Rc;

    let bytes = READING_SAMPLE.as_bytes().to_vec();
    let calls = NoCalls;
    let host = Host::new(std::iter::empty(), &calls);
    let opened = open_lyrics(
        &host,
        &karastella_core::settings::Settings::default(),
        &OpenRequest {
            bytes: bytes.clone(),
            ext: "lrc".into(),
            ..OpenRequest::default()
        },
    )
    .ok()?;
    let mut s = Session::from_opened(opened, bytes);
    let (tid, lid) = {
        let t = &s.document().tracks[0];
        (t.id, t.lines.first()?.id)
    };
    s.select(Selection::at(
        tid,
        lid,
        if ruby {
            Station::Unit(2)
        } else {
            Station::Head
        },
    ));
    let s = Rc::new(RefCell::new(s));
    let r = crate::studio_reading::Reading::new(crate::studio_reading::Host {
        with_session: Rc::new(move |f: &mut dyn FnMut(&mut Session)| {
            f(&mut s.borrow_mut());
            true
        }),
        tapping: Rc::new(|| false),
        changed: Rc::new(|| {}),
        status: Rc::new(|m: &str| println!("讀音的樣本：{m}")),
        keep_impact: Rc::new(|_d| {}),
    });
    if ruby {
        r.open_ruby();
    } else {
        r.open_kana_line();
    }
    Some(r)
}

/// 讀音對話框的樣本（和 Qt 版同一份；合成的句子）。
pub const READING_SAMPLE: &str = "[00:05.00]<00:05.00>春<00:05.40>の<00:05.70>雨<00:06.10>が<00:06.40>街<00:06.80>を<00:07.10>濡<00:07.50>ら<00:07.80>す<00:08.20>\n@Ruby1=春,はる\n@Ruby2=雨,あめ\n";

/// 做好的「編輯曲目資訊」（做完再出圖對照）：走真的 `Meta::open_edit`，文件是合成的
/// （標題、演唱者兩位、專輯、製作的標籤兩個，開頭兩行資訊區塊），全曲偏移 +120 ms。
pub fn meta_impl_sample() -> Option<std::rc::Rc<crate::studio_meta::Meta>> {
    use karastella_core::edit::open::{OpenRequest, open_lyrics};
    use karastella_core::edit::session::Session;
    use karastella_core::plugins::host::{Host, NoCalls};
    use std::cell::RefCell;
    use std::rc::Rc;

    let text = "[ti:樣本曲 A]\n[ar:樣本演唱者/範例歌手]\n[al:樣本專輯]\n[by:樣本製作者]\n[offset:120]\n\
                [00:00.00]樣本曲 A\n[00:01.00]作詞：某作詞人\n[00:02.00]作曲：某作曲人\n\
                [00:05.00]<00:05.00>春<00:05.40>の<00:05.70>雨<00:06.20>\n";
    let bytes = text.as_bytes().to_vec();
    let calls = NoCalls;
    let host = Host::new(std::iter::empty(), &calls);
    let mut settings = karastella_core::settings::Settings::default();
    settings.conventions.recognize_info = true;
    let opened = open_lyrics(
        &host,
        &settings,
        &OpenRequest {
            bytes: bytes.clone(),
            ext: "lrc".into(),
            ..OpenRequest::default()
        },
    )
    .ok()?;
    let s = Rc::new(RefCell::new(Session::from_opened(opened, bytes)));
    let meta = crate::studio_meta::Meta::new(crate::studio_meta::Host {
        with_session: Rc::new(move |f: &mut dyn FnMut(&mut Session)| {
            f(&mut s.borrow_mut());
            true
        }),
        setting: Rc::new(|_s: &Session, _k: &[&str]| None),
        tapping: Rc::new(|| false),
        changed: Rc::new(|| {}),
        status: Rc::new(|_m: &str| {}),
        keep_impact: Rc::new(|_d| {}),
    });
    meta.open_edit();
    Some(meta)
}

/// 管理演唱者的藍圖：和 Qt 版一樣有欄名的四欄表格（名稱｜讀音｜顏色｜種類），顏色欄寫來源。
pub fn singers_table_sample() -> Option<crate::StudioSingersDialog> {
    singers_sample_with(true, true)
}

fn singers_sample_with(auto: bool, table: bool) -> Option<crate::StudioSingersDialog> {
    let d = crate::StudioSingersDialog::new().ok()?;
    let m = |x: &str| crate::studio_transform::plain(crate::tc("Marks", "", x));
    d.set_text(crate::SingersText {
        title: m("管理演唱者").into(),
        add: m("新增…(&A)").into(),
        edit: m("編輯…(&E)").into(),
        remove: m("刪除…(&D)").into(),
        up: m("上移(&U)").into(),
        down: m("下移(&W)").into(),
        recolor: m("變更顏色…(&C)").into(),
        by_list: m("依此順序決定第一位與自動的顏色（不依演唱的句數）(&O)").into(),
        close: m("關閉").into(),
        empty: m("尚無演唱者：請按「新增…」。").into(),
        h_name: m("名稱").into(),
        h_reading: m("讀音").into(),
        h_color: m("顏色").into(),
        h_kind: m("種類").into(),
    });
    d.set_table(table);
    use karastella_core::ir::SingerKind as K;
    // （名稱, 讀音, 種類, 用到幾行, 自己指定的顏色, 自動的顏色, 自動的來源）
    let rows = [
        (
            "A",
            "えー",
            K::Person,
            3,
            None,
            Some("#e05ba5"),
            "自動（第 1 色）",
        ),
        (
            "B",
            "びー",
            K::Person,
            4,
            None,
            Some("#40b0ff"),
            "自動・已唱色",
        ),
        ("C", "", K::Person, 1, Some("#FF5050"), None, ""),
        (
            "全員",
            "ぜんいん",
            K::All,
            2,
            None,
            Some("#ffc20e"),
            "自動・合唱色",
        ),
        ("D", "", K::Person, 0, None, None, "自動（未演唱）"),
    ];
    let rows: Vec<crate::SingerRow> = rows
        .iter()
        .map(|(name, reading, kind, n, own, auto_color, src)| {
            let color = own.or(if auto { *auto_color } else { None });
            let rgb = color.and_then(crate::studio_singers::hex_rgb);
            let usage = m("用到 {0} 行").replace("{0}", &n.to_string());
            let color_text = match own {
                Some(c) => (*c).to_string(),
                None => (*src).to_string(),
            };
            let usage = match (auto, own) {
                _ if table => usage,
                (_, Some(c)) if auto => format!("{usage}　{c}"),
                (true, None) => format!("{usage}　{src}"),
                _ => usage,
            };
            crate::SingerRow {
                name: (*name).into(),
                reading: (*reading).into(),
                kind: crate::studio_singers::kind_text(*kind).into(),
                usage: usage.into(),
                color: rgb.map_or_else(slint::Brush::default, |(r, g, b)| {
                    slint::Brush::SolidColor(slint::Color::from_rgb_u8(r, g, b))
                }),
                has_color: rgb.is_some(),
                color_text: color_text.into(),
            }
        })
        .collect();
    d.set_rows(ModelRc::new(VecModel::from(rows)));
    d.set_current(1);
    Some(d)
}

/// Rust 版「崩潰後復原」的藍圖。樣本是合成的：三份自動存檔、選第二份（原來是歌詞檔）；
/// 時間的字照 Qt 版 QLocale 短格式印出來的（`code`：zh／ja／en）。`asking`＝畫捨棄前的確認（PV-430）。
pub fn recovery_sample(code: &str, asking: bool) -> Option<crate::StudioRecoveryDialog> {
    let d = crate::StudioRecoveryDialog::new().ok()?;
    let a = |s: &str| crate::studio_transform::plain(crate::tc("Autosave", "", s));
    d.set_text(crate::RecoveryText {
        title: a("崩潰後復原").into(),
        h_name: a("專案").into(),
        h_saved: a("自動存檔時間").into(),
        h_project: a("專案檔最後儲存").into(),
        recover: a("復原(&R)").into(),
        discard: a("捨棄…(&D)").into(),
        later: a("稍後再決定(&L)").into(),
        open: a("開啟所在資料夾(&O)").into(),
    });
    d.set_head(a("上次未正常結束。以下是當時自動儲存的文件，要復原嗎？").into());
    let times: [&str; 4] = match code {
        "ja" => [
            "2000/01/04 0:00",
            "2000/01/03 0:00",
            "2000/01/02 0:00",
            "2000/01/01 0:00",
        ],
        "en" => [
            "1/4/00 12:00\u{202f}AM",
            "1/3/00 12:00\u{202f}AM",
            "1/2/00 12:00\u{202f}AM",
            "1/1/00 12:00\u{202f}AM",
        ],
        _ => [
            "2000/01/04 上午12:00",
            "2000/01/03 上午12:00",
            "2000/01/02 上午12:00",
            "2000/01/01 上午12:00",
        ],
    };
    let never = a("從未儲存");
    let row = |name: String, saved: &str, project: String| crate::RecoveryRow {
        name: name.into(),
        saved: saved.into(),
        project: project.into(),
    };
    let rows = vec![
        row("樣本曲 A.ktnproj".into(), times[0], times[1].into()),
        row("樣本曲 B.lrc".into(), times[2], never.clone()),
        row(a("未命名"), times[3], never),
    ];
    d.set_rows(ModelRc::new(VecModel::from(rows)));
    d.set_current(1);
    d.set_where(
        crate::tf(
            "Autosave",
            "原始歌詞檔：{0}（復原後將以未儲存的專案開啟）",
            &[r"D:\Karastella\歌詞\樣本曲 B.lrc"],
        )
        .into(),
    );
    if asking {
        d.set_asking(true);
        d.set_ask_text(
            crate::tf(
                "Autosave",
                "要刪除「{0}」的自動存檔嗎？刪除後將無法復原。",
                &["樣本曲 B.lrc"],
            )
            .into(),
        );
        d.set_ask_yes(a("捨棄(&D)").into());
        d.set_ask_no(a("取消").into());
    }
    Some(d)
}

/// Rust 版「工具 ▸ 慣例 Profile ▸ 管理…」的藍圖（和 Qt 版的圖並排）。樣本和 Qt 版同一份：內建的、目前的「三行一組的檔」、「字幕用」，選目前的。
/// `asking`＝畫刪除前的確認（PV-431）。
pub fn profiles_sample(asking: bool) -> Option<crate::StudioProfilesDialog> {
    let d = crate::StudioProfilesDialog::new().ok()?;
    let p = |s: &str| crate::studio_transform::plain(crate::tc("Profiles", "", s));
    d.set_text(crate::ProfilesText {
        title: p("慣例 Profile 管理").into(),
        apply: p("套用(&A)").into(),
        rename: p("重新命名…(&N)").into(),
        remove: p("刪除(&D)").into(),
        export_file: p("匯出…(&E)").into(),
        import_file: p("匯入…(&I)").into(),
        close: p("關閉").into(),
    });
    let rows = [
        p("預設（內建）"),
        crate::tf("Profiles", "{0}（目前）", &["三行一組的檔"]),
        "字幕用".to_string(),
    ];
    d.set_rows(sv(&rows.iter().map(String::as_str).collect::<Vec<_>>()));
    d.set_current(1);
    if asking {
        d.set_asking(true);
        d.set_ask_text(crate::tf("Profiles", "要刪除「{0}」嗎？", &["三行一組的檔"]).into());
        d.set_ask_yes(p("刪除(&D)").into());
        d.set_ask_no(crate::studio_transform::plain(crate::tc("Autosave", "", "取消")).into());
    }
    Some(d)
}

/// 「工具 ▸ 修復捷徑…」的樣稿（Qt 版 `links.py` 的 `LinksDialog`）。字用 Qt 版同一組（情境 Links）；
/// 現況放在勾選下面一行，所以拿掉 Qt 版接在同一行時的全形括號。五列的現況：兩個現在有、一個指向舊的位置、一個沒有、
/// 一個同名但不是 Karastella（路徑都是虛構的例子）。
#[must_use]
pub fn links_sample() -> Option<crate::BpLinks> {
    let t = |s: &str| crate::tc("Links", "", s);
    let bare = |s: String| -> slint::SharedString {
        s.trim_start_matches('（').trim_end_matches('）').into()
    };
    let lyrics = t("{lyrics}（桌面歌詞）");
    let d = crate::BpLinks::new().ok()?;
    d.set_window_title(t("修復捷徑").into());
    d.set_note(
        t("請勾選需要的捷徑；取消勾選會刪除既有的捷徑。按「確定」後，將再次列出要執行的動作。僅會建立或刪除 {app} 本身的捷徑。")
            .into(),
    );
    let row = |text: String, status: String, checked: bool, tone: i32| crate::BpLinkRow {
        text: text.into(),
        status: bare(status),
        checked,
        tone,
    };
    d.set_rows(ModelRc::new(VecModel::from(vec![
        row(
            t("開始功能表：{0}").replace(
                "{0}",
                karastella_core::brand::english(karastella_core::brand::App::Studio),
            ),
            t("（已建立）"),
            true,
            0,
        ),
        row(
            t("開始功能表：{0}").replace("{0}", &lyrics),
            t("（已建立）"),
            true,
            0,
        ),
        row(
            t("桌面：{0}").replace(
                "{0}",
                karastella_core::brand::english(karastella_core::brand::App::Studio),
            ),
            t("（指向舊的位置：{0}；按「確定」後將修復）")
                .replace("{0}", r"C:\Apps\Kotonoha\Kotonoha Studio.exe"),
            true,
            1,
        ),
        row(
            t("桌面：{0}").replace("{0}", &lyrics),
            t("（未建立）"),
            false,
            0,
        ),
        row(
            t("登入 Windows 時自動啟動 {0}").replace("{0}", &lyrics),
            t("（已有同名但不屬於 {app} 的捷徑：{0}；不會變更）")
                .replace("{0}", r"C:\Tools\LyricsHelper\helper.exe"),
            false,
            2,
        ),
    ])));
    d.set_ok_text(crate::tc("Options", "", "確定").into());
    d.set_cancel_text(crate::tc("Options", "", "取消").into());
    Some(d)
}
