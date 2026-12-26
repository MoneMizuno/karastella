use super::*;
use crate::formats::read::ReadOptions;
use crate::formats::{FormatId, lrc_read};
use crate::ir::{Ms, Segment};

// 這裡驗的是顯示端的上限，不是讀檔的時間上限：讀檔照預設的 2 秒在慢機器的 debug 建置上會時好時壞
// （較舊的 macOS 機器上 5,000 個單位的那一列偶爾讀超過 2 秒），所以只在這裡放寬到 60 秒（產品的預設不變）
fn doc(text: &str) -> Document {
    let mut o = ReadOptions::default();
    o.limits.timeout = std::time::Duration::from_secs(60);
    lrc_read::read(text.as_bytes(), FormatId::A2, &o)
        .unwrap()
        .document
}

fn opts() -> Options {
    Options {
        ctx: TimeContext::with_audio(60_000),
        ..Options::default()
    }
}

fn roles(s: &Scene) -> Vec<&'static str> {
    s.rows.iter().map(|r| r.role).collect()
}

fn text(u: &Unit) -> String {
    u.runs.iter().map(|r| r.text.as_str()).collect()
}

#[test]
fn current_and_next_lines_with_unit_times() {
    let d =
        doc("[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>\n[00:03.00]<00:03.00>う<00:03.50>え\n");
    let x = Display::build(&d, &opts());
    // 第一行之前：照第一行開始時的版面擺好（第一行在最上面、還沒唱，下一行是預告），開始時不重排
    let s = x.scene_at(500);
    assert_eq!(roles(&s), vec!["main", "next"]);
    assert_eq!(s.rows[0].units[0].start, Some(1000));
    assert_eq!((s.valid_from, s.valid_until), (i64::MIN, 1000));
    let s = x.scene_at(1200);
    assert_eq!(roles(&s), vec!["main", "next"]);
    let u = &s.rows[0].units;
    assert_eq!(
        (u[0].start, u[0].end, u[1].start, u[1].end),
        (Some(1000), Some(1500), Some(1500), Some(2000))
    );
    assert_eq!((s.valid_from, s.valid_until), (1000, 3000));
    assert_eq!(x.next_change(1200), Some(3000));
    // 最後一行：沒有預告；最後一個字推到上限
    let s = x.scene_at(3200);
    assert_eq!(roles(&s), vec!["main"]);
    assert_eq!(s.rows[0].units[1].end, Some(8500));
    let json = serde_json::to_value(&s).unwrap();
    assert_eq!(json["v"], 2);
    assert_eq!(json["state"], "lyrics");
    assert!(json["rows"][0].get("line").is_none());
    assert_eq!(json["rows"][0]["units"][0]["runs"][0]["font"], "ja");
}

#[test]
fn same_start_lines_go_to_the_simultaneous_place() {
    let d = doc("[00:01.00]あ\n[00:01.00]い\n[00:02.00]う\n");
    let s = Display::build(&d, &opts()).scene_at(1500);
    assert_eq!(roles(&s), vec!["main", "simultaneous", "next"]);
    assert_eq!(s.rows[1].slot, Some(0));
    assert_eq!(s.reserve.simultaneous, 1);
    // 沒有逐字時間：整行一段
    assert_eq!(s.rows[0].units.len(), 1);
    assert_eq!(
        (s.rows[0].units[0].start, s.rows[0].units[0].end),
        (Some(1000), Some(2000))
    );
    // 「同時歌詞：不顯示」也管這些行
    let o = Options {
        simultaneous: false,
        ..opts()
    };
    assert_eq!(
        roles(&Display::build(&d, &o).scene_at(1500)),
        vec!["main", "next"]
    );
}

#[test]
fn untimed_units_merge_into_the_previous_end() {
    let d = doc("[00:01.00]<00:01.00>あ<00:01.40>い う\n");
    let s = Display::build(&d, &opts()).scene_at(1100);
    let u = &s.rows[0].units;
    assert!(u.iter().all(|x| x.start.is_some() && x.end.is_some()));
    assert!(u.windows(2).all(|w| w[0].end <= w[1].start));
}

#[test]
fn file_offset_is_in_the_effective_times() {
    // [offset:+500]＝提早 0.5 秒（IR 的偏移是 −500）
    let d = doc("[offset:+500]\n[00:02.00]<00:02.00>あ<00:03.00>\n");
    let s = Display::build(&d, &opts()).scene_at(1600);
    assert_eq!(roles(&s), vec!["main"]);
    assert_eq!(
        (s.rows[0].units[0].start, s.rows[0].units[0].end),
        (Some(1500), Some(2500))
    );
}

#[test]
fn simultaneous_slots_are_fixed_by_simulating_the_whole_song() {
    use crate::ir::{Track, TrackRole};
    // 主歌詞兩行；同時歌詞軌兩行，時間重疊：先出現的在第 0 列，後出現的在第 1 列，出現後不移動
    let mut d = doc("[00:01.00]あ\n[00:05.00]い\n");
    let mut sim = Track::new(Id::new(100).unwrap(), TrackRole::Simultaneous);
    let a = doc("[00:01.50]か\n[00:02.00]き\n");
    let mut lines = a.tracks[0].lines.clone();
    for (n, l) in lines.iter_mut().enumerate() {
        l.id = Id::new(200 + u32::try_from(n).unwrap()).unwrap();
        for (k, w) in l.words.iter_mut().enumerate() {
            w.id = Id::new(300 + u32::try_from(n * 10 + k).unwrap()).unwrap();
        }
    }
    sim.lines = lines;
    d.tracks.push(sim);
    let x = Display::build(&d, &opts());
    let s = x.scene_at(2500);
    let slots: Vec<(String, Option<usize>)> = s
        .rows
        .iter()
        .filter(|r| r.role == "simultaneous")
        .map(|r| (text(&r.units[0]), r.slot))
        .collect();
    assert_eq!(slots, vec![("か".into(), Some(0)), ("き".into(), Some(1))]);
    assert_eq!(x.reserve.simultaneous, 2);
    // 跳回再跳過去：同一行在同一個位置
    let again = x.scene_at(2600);
    assert_eq!(
        again
            .rows
            .iter()
            .filter(|r| r.role == "simultaneous")
            .count(),
        2
    );
    assert!(!x.overflow);
}

#[test]
fn ruby_offsets_are_utf16_over_the_row() {
    use crate::ir::{Base, Reading};
    let mut d = doc("[00:01.00]<00:01.00>あ<00:01.40>漢字<00:02.00>\n");
    let w = &mut d.tracks[0].lines[0].words[1];
    w.readings = vec![Reading {
        text: "かんじ".into(),
        base: Some(Base { from: 0, to: 2 }),
        span: 1,
        segments: vec![
            Segment {
                text: "かん".into(),
                start: Ms::new(1400),
            },
            Segment {
                text: "じ".into(),
                start: Ms::new(1700),
            },
        ],
    }];
    let o = Options {
        reading: ReadingDisplay::Ruby,
        ..opts()
    };
    let x = Display::build(&d, &o);
    assert_eq!(x.reserve.ruby, 1);
    let s = x.scene_at(1500);
    let r = &s.rows[0].units[1].ruby[0];
    assert_eq!((r.from, r.to), (1, 3));
    let segs: Vec<(&str, Option<i64>, Option<i64>)> = r
        .segs
        .iter()
        .map(|g| (g.text.as_str(), g.start, g.end))
        .collect();
    assert_eq!(
        segs,
        vec![
            ("かん", Some(1400), Some(1700)),
            ("じ", Some(1700), Some(2000))
        ]
    );
    // 讀音不顯示時沒有 ruby
    assert!(
        Display::build(&d, &opts()).scene_at(1500).rows[0].units[1]
            .ruby
            .is_empty()
    );
    // 雙行：另成讀音列（沒有讀音的單位用原文）
    let o = Options {
        reading: ReadingDisplay::DualLine,
        ..opts()
    };
    let x = Display::build(&d, &o);
    let s = x.scene_at(1500);
    assert_eq!(roles(&s), vec!["main", "reading"]);
    let texts: Vec<String> = s.rows[1].units.iter().map(text).collect();
    assert_eq!(texts, vec!["あ", "かん", "じ"]);
    assert_eq!(x.reserve.main_reading, 1);
    assert_eq!(x.reserve.ruby, 0);
}

#[test]
fn fonts_follow_the_track_judgment_with_the_kana_exception() {
    // 整首判成中文（中文行過半），有假名的那一行用日文字型
    let d = doc("[00:01.00]我們說話\n[00:02.00]時間過去\n[00:03.00]東京へ行く\n");
    let x = Display::build(&d, &opts());
    let font_of = |t: i64| x.scene_at(t).rows[0].units[0].runs[0].font;
    assert_eq!(font_of(1100), Font::ZhHant);
    assert_eq!(font_of(3100), Font::Ja);
    // 日文歌裡全是漢字的那一行也用日文
    let d = doc("[00:01.00]ありがとう\n[00:02.00]東京大学\n[00:03.00]さよなら\n");
    let x = Display::build(&d, &opts());
    assert_eq!(x.scene_at(2100).rows[0].units[0].runs[0].font, Font::Ja);
    // 這首的指定最優先
    let o = Options {
        song_cjk: Some(Cjk::ZhHans),
        ..opts()
    };
    assert_eq!(
        Display::build(&d, &o).scene_at(2100).rows[0].units[0].runs[0].font,
        Font::ZhHans
    );
}

#[test]
fn a_unit_of_only_spaces_takes_the_font_of_its_neighbours() {
    // 英文行裡自己一個單位的空格，逐單位分段時被分到「其他」字型（空隙忽大忽小）；照整行分要是拉丁
    let d = doc(
        "[00:01.00]<00:01.00>day,<00:01.50> <00:01.70>won<00:02.00>der<00:02.30>ful<00:02.60>\n",
    );
    let x = Display::build(&d, &opts());
    let row = &x.scene_at(1100).rows[0];
    let texts: Vec<String> = row.units.iter().map(text).collect();
    assert_eq!(texts, ["day,", " ", "won", "der", "ful"]);
    for u in &row.units {
        for r in &u.runs {
            assert_eq!(r.font, Font::Latin, "{:?}", r.text);
        }
    }
    // 中日文行裡的空格單位照樣跟著前後的字（不是「其他」）
    let d = doc("[00:01.00]<00:01.00>東京<00:01.50>　<00:01.70>へ行く<00:02.20>\n");
    let x = Display::build(&d, &opts());
    let row = &x.scene_at(1100).rows[0];
    assert_eq!(row.units[1].runs[0].text, "　");
    assert_eq!(row.units[1].runs[0].font, Font::Ja);
}

#[test]
fn countdown_before_a_long_gap() {
    let d = doc("[00:10.00]<00:10.00>あ<00:11.00>\n[00:12.00]い\n");
    let o = Options {
        countdown_gap_ms: Some(5_000),
        ..opts()
    };
    let x = Display::build(&d, &o);
    let cd = x.scene_at(8_000).countdown.unwrap();
    assert_eq!((cd.start, cd.end, cd.cell), (7_000, 10_000, None));
    assert_eq!(x.scene_at(5_000).countdown, None);
    // 兩行之間只有 1 秒：沒有倒數
    assert_eq!(x.scene_at(11_500).countdown, None);
    assert_eq!(x.next_change(0), Some(7_000));
}

#[test]
fn singer_part_emphasis_and_end_marker() {
    use crate::ir::{Singer as IrSinger, SingerKind};
    let mut d = doc("[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>\n");
    let sid = Id::new(900).unwrap();
    d.singers.push(IrSinger {
        id: sid,
        name: "A".into(),
        reading: None,
        color: Some("#FF0000".into()),
        kind: SingerKind::default(),
    });
    let l = &mut d.tracks[0].lines[0];
    l.singers = vec![sid];
    l.marks.end = true;
    l.words[1].part = Some(Part::Backing);
    l.words[1].emphasis = true;
    let s = Display::build(&d, &opts()).scene_at(1200);
    let r = &s.rows[0];
    assert_eq!(
        r.singer,
        Some(Singer {
            color: "#FF0000".into(),
            index: 0
        })
    );
    assert!(r.end_marker);
    assert_eq!(
        (r.units[1].part, r.units[1].emphasis),
        (Some("backing"), true)
    );
    let json = serde_json::to_value(&s).unwrap();
    assert!(json["rows"][0]["units"][0].get("part").is_none());

    // 軌的預設聲部：自己沒標的照它，標了別的照自己的（ir-reference §4.4）
    d.tracks[0].default_part = Some(Part::Backing);
    d.tracks[0].lines[0].words[1].part = Some(Part::Lead);
    let s = Display::build(&d, &opts()).scene_at(1200);
    let parts: Vec<_> = s.rows[0].units.iter().map(|u| u.part).collect();
    assert_eq!(parts, [Some("backing"), Some("lead")]);
}

#[test]
fn the_reading_row_keeps_the_part_but_not_the_emphasis() {
    // 雙行：假名那一列照單位的聲部（伴唱跟著淡化），強調只標在本文那一列
    let mut d = doc("@Ruby1=言,こと\n[00:01.00]<00:01.00>言<00:01.50>葉<00:02.00>\n");
    for w in &mut d.tracks[0].lines[0].words {
        w.part = Some(Part::Backing);
        w.emphasis = true;
    }
    let o = Options {
        reading: ReadingDisplay::DualLine,
        ..opts()
    };
    let s = Display::build(&d, &o).scene_at(1200);
    let row = |role: &str| s.rows.iter().find(|r| r.role == role).expect("有這一列");
    assert!(
        row("main")
            .units
            .iter()
            .all(|u| u.part == Some("backing") && u.emphasis)
    );
    assert!(
        row("reading")
            .units
            .iter()
            .all(|u| u.part == Some("backing") && !u.emphasis)
    );
}

#[test]
fn a_line_shown_as_one_piece_is_marked_only_when_all_of_it_is() {
    // 整行沒有時間時整行一段：全部標了同一種才算
    let mut d = doc("[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>\n");
    let line = &mut d.tracks[0].lines[0];
    line.start = None;
    line.end = None;
    for w in &mut line.words {
        w.start = None;
        w.end = None;
        w.part = Some(Part::Backing);
        w.emphasis = true;
    }
    let times = TrackTimes::new(&d, &d.tracks[0], opts().ctx);
    assert_eq!(
        whole_marks(&times, &d.tracks[0].lines[0]),
        (Some("backing"), true)
    );
    let mut e = d.clone();
    e.tracks[0].lines[0].words[1].part = None;
    e.tracks[0].lines[0].words[0].emphasis = false;
    let times = TrackTimes::new(&e, &e.tracks[0], opts().ctx);
    assert_eq!(whole_marks(&times, &e.tracks[0].lines[0]), (None, false));
}

#[test]
fn untagged_stall_runs_are_filled_only_for_display() {
    // 「い」後面漏編的全形空白：前一個字維持到下一個字前 75 ms，空白只在末段短暫掃（space-pullback §2 (B)）
    let d = doc("[00:01.00]<00:01.00>あ<00:01.50>い　<00:02.50>う<00:03.00>\n");
    let x = Display::build(&d, &opts());
    let u = &x.scene_at(1600).rows[0].units;
    let got: Vec<(String, Option<i64>, Option<i64>)> =
        u.iter().map(|u| (text(u), u.start, u.end)).collect();
    assert_eq!(
        got,
        vec![
            ("あ".into(), Some(1000), Some(1500)),
            ("い".into(), Some(1500), Some(2425)),
            ("　".into(), Some(2425), Some(2500)),
            ("う".into(), Some(2500), Some(3000)),
        ]
    );
    // 文件本身不動（不改檔）
    assert_eq!(d.tracks[0].lines[0].words.len(), 3);
    // 關掉時照原樣
    let o = Options {
        stall: None,
        ..opts()
    };
    let u = &Display::build(&d, &o).scene_at(1600).rows[0].units;
    assert_eq!((text(&u[1]), u[1].end), ("い　".into(), Some(2500)));
    // 已有標籤的停留字元段不動
    let d = doc("[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>　<00:02.50>う<00:03.00>\n");
    let u = &Display::build(&d, &opts()).scene_at(1600).rows[0].units;
    assert_eq!((text(&u[2]), u[2].start), ("　".into(), Some(2000)));
}

#[test]
fn limits_keep_the_scene_inside_the_render_checks() {
    // 一個很長的單位（3,500 字）：切成每段 1,000 字以內
    let long = "あ".repeat(3_500);
    let d = doc(&format!("[00:01.00]<00:01.00>{long}<00:02.00>\n"));
    let s = Display::build(&d, &opts()).scene_at(1500);
    let runs = &s.rows[0].units[0].runs;
    assert!(runs.len() == 4 && runs.iter().all(|r| r.text.chars().count() <= MAX_RUN_CHARS));
    assert_eq!(
        runs.iter().map(|r| r.text.chars().count()).sum::<usize>(),
        3_500
    );
    // 一列 5,000 個單位：併成 4,096 個，時間仍成對
    let mut line = String::from("[00:01.00]");
    for k in 0..5_000 {
        line.push_str(&format!("<00:{:02}.{:02}>あ", 1 + k / 100 % 50, k % 100));
    }
    let d = doc(&format!("{line}\n"));
    let s = Display::build(&d, &opts()).scene_at(1_000);
    let u = &s.rows[0].units;
    assert_eq!(u.len(), MAX_ROW_UNITS);
    assert!(u.iter().all(|x| x.start.is_some() == x.end.is_some()));
    // 整首超過上限：不建、顯示視圖只有 message
    let many: String = (0..MAX_GROUPS + 1)
        .map(|k| format!("[{:02}:{:02}.00]あ\n", k / 60 % 100, k % 60))
        .collect();
    let x = Display::build(&doc(&many), &opts());
    assert!(x.too_large);
    let s = x.scene_at(0);
    assert_eq!((s.state, s.rows.len()), ("message", 0));
}

/// 顯示視圖都在渲染模組的檢查範圍內（apps/karastella_qt/render/host.py 的 check_scene 同一組規則）。
fn check(s: &Scene) -> Result<(), String> {
    if s.rows.len() > MAX_SCENE_ROWS {
        return Err(format!("{} 列", s.rows.len()));
    }
    let pair = |a: Option<i64>, b: Option<i64>| match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => a <= b,
        _ => false,
    };
    for r in &s.rows {
        if r.units.len() > MAX_ROW_UNITS || r.slot.is_some_and(|x| x >= 64) {
            return Err(format!("列 {r:?}"));
        }
        for u in &r.units {
            if !pair(u.start, u.end)
                || u.runs.is_empty()
                || u.runs.len() > MAX_UNIT_RUNS
                || u.ruby.len() > MAX_UNIT_RUBY
            {
                return Err(format!("單位 {u:?}"));
            }
            if u.runs
                .iter()
                .any(|x| x.text.chars().count() > MAX_RUN_CHARS)
            {
                return Err("字型段太長".into());
            }
            for rb in &u.ruby {
                if rb.from > rb.to
                    || rb.runs.is_empty()
                    || rb.segs.is_empty()
                    || rb.segs.len() > MAX_RUBY_SEGS
                {
                    return Err(format!("讀音 {rb:?}"));
                }
                if rb.segs.iter().any(|g| !pair(g.start, g.end)) {
                    return Err(format!("讀音段 {rb:?}"));
                }
            }
        }
    }
    if let Some(c) = s.countdown
        && c.start > c.end
    {
        return Err("倒數倒過來".into());
    }
    Ok(())
}

mod props {
    use super::*;
    use proptest::prelude::*;

    const PIECES: [&str; 8] = ["あ", "漢", "ー", "　", "、", "A", "っ", "😀"];

    /// （行頭的時間, [(字的序號, 相對行頭的時間)]）
    type Lines = [(u32, Vec<(usize, Option<u32>)>)];

    fn lrc(lines: &Lines) -> String {
        let t = |ms: u32| {
            format!(
                "{:02}:{:02}.{:02}",
                ms / 60_000,
                ms / 1000 % 60,
                ms / 10 % 100
            )
        };
        let mut out = String::new();
        for (start, words) in lines {
            out.push_str(&format!("[{}]", t(*start)));
            for (p, w) in words {
                if let Some(w) = w {
                    out.push_str(&format!("<{}>", t(start + w)));
                }
                out.push_str(PIECES[*p]);
            }
            out.push('\n');
        }
        out
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 200, ..ProptestConfig::default() })]

        #[test]
        fn every_scene_passes_the_render_checks(
            lines in prop::collection::vec((0u32..120_000, prop::collection::vec((0usize..8, prop::option::of(0u32..9_000)), 0..8)), 0..12),
            mode in 0u8..3,
            stall in any::<bool>(),
            times in prop::collection::vec(-1_000i64..130_000, 1..20),
        ) {
            let d = doc(&lrc(&lines));
            let o = Options {
                reading: [ReadingDisplay::None, ReadingDisplay::Ruby, ReadingDisplay::DualLine][usize::from(mode)],
                stall: stall.then(crate::edit::session::StallOptions::default),
                countdown_gap_ms: Some(3_000),
                ..opts()
            };
            let x = Display::build(&d, &o);
            let mut ts = times.clone();
            ts.extend(x.changes.iter().copied());
            for t in ts {
                let s = x.scene_at(t);
                prop_assert!(check(&s).is_ok(), "{:?} at {t}: {:?}", check(&s), s);
                // 適用範圍包含這個時刻、下一次變化在範圍的結尾
                prop_assert!(s.valid_from <= t && t < s.valid_until);
                prop_assert_eq!(x.next_change(t), (s.valid_until != i64::MAX).then_some(s.valid_until));
                // 範圍裡任何一刻的視圖都一樣（內容只在變化的時刻改）
                if s.valid_until != i64::MAX {
                    prop_assert_eq!(&x.scene_at(s.valid_until - 1).rows, &s.rows);
                }
            }
        }
    }
}

#[test]
fn translation_track_is_picked_by_setting() {
    let mut d = doc("[00:01.00]あ\n");
    let mut tr = |id: u32, lang: Option<&str>, name: Option<&str>| {
        let mut t = Track::new(Id::new(id).unwrap(), TrackRole::Translation);
        t.lang = lang.map(Into::into);
        t.name = name.map(Into::into);
        d.tracks.push(t);
    };
    tr(10, Some("en"), Some("English"));
    tr(11, Some("zh-Hant"), Some("中文"));
    let one = |n: u32| Translations::One(Id::new(n).unwrap());
    assert_eq!(pick_translation(&d, true, "auto", true), one(10));
    assert_eq!(
        pick_translation(&d, false, "auto", true),
        Translations::None
    );
    assert_eq!(pick_translation(&d, true, "lang:zh-hant", true), one(11));
    // 主標籤相同也算
    assert_eq!(pick_translation(&d, true, "lang:zh", true), one(11));
    assert_eq!(pick_translation(&d, true, "name:中文", true), one(11));
    // 找不到：照 fallback
    assert_eq!(pick_translation(&d, true, "lang:ko", true), one(10));
    assert_eq!(
        pick_translation(&d, true, "lang:ko", false),
        Translations::None
    );
    // 沒有翻譯軌
    let bare = doc("[00:01.00]あ\n");
    assert_eq!(
        pick_translation(&bare, true, "auto", true),
        Translations::None
    );
}

#[test]
fn time_only_readings_are_not_shown_as_ruby() {
    use crate::ir::Reading;
    // 假名單位上的只存時間的讀音（文字和親文字相同）：ルビ模式不顯示；真正的讀音照常顯示
    let mut d = doc("[00:01.00]<00:01.00>ら<00:01.40>漢<00:02.00>
");
    let line = &mut d.tracks[0].lines[0];
    line.words[0].readings = vec![Reading {
        text: "ら".into(),
        base: None,
        span: 1,
        segments: vec![Segment {
            text: "ら".into(),
            start: Ms::new(1050),
        }],
    }];
    line.words[1].readings = vec![Reading {
        text: "かん".into(),
        base: None,
        span: 1,
        segments: Vec::new(),
    }];
    let o = Options {
        reading: ReadingDisplay::Ruby,
        ..opts()
    };
    let s = Display::build(&d, &o).scene_at(1500);
    assert!(s.rows[0].units[0].ruby.is_empty());
    assert_eq!(s.rows[0].units[1].ruby.len(), 1);
}

#[test]
fn an_untimed_reading_inside_a_long_unit_takes_its_share_of_the_time() {
    use crate::ir::{Base, Reading};
    // 整行只有一個時間的行（「光る」四個字，1000～2000）：「光」的讀音照它在單位裡的位置；開頭的「「」在開始的那一刻
    // 就亮，掃光從「光」開始、三個字分 1000 ms，所以「光」是 1000～1333
    let mut d = doc("[00:01.00]<00:01.00>「光る」<00:02.00>\n");
    d.tracks[0].lines[0].words[0].readings = vec![Reading {
        text: "ひか".into(),
        base: Some(Base { from: 1, to: 2 }),
        span: 1,
        segments: Vec::new(),
    }];
    let o = Options {
        reading: ReadingDisplay::Ruby,
        ..opts()
    };
    let s = Display::build(&d, &o).scene_at(1100);
    let r = s.rows[0].units.iter().flat_map(|u| &u.ruby).next().unwrap();
    assert_eq!((r.segs[0].start, r.segs[0].end), (Some(1000), Some(1333)));
    // 照檔案原樣（不切）時照整個單位的四個字分
    let o = Options { stall: None, ..o };
    let s = Display::build(&d, &o).scene_at(1100);
    let r = &s.rows[0].units[0].ruby[0];
    assert_eq!((r.segs[0].start, r.segs[0].end), (Some(1250), Some(1500)));
}

#[test]
fn rows_of_every_other_line_are_alt() {
    // 左右交錯（對齊 alternate）：第 2、4…行那一組的列帶 alt，下一行預告照它自己那一行
    let d = doc("[00:01.00]あ\n[00:02.00]い\n[00:03.00]う\n");
    let x = Display::build(&d, &opts());
    let alts = |t: i64| x.scene_at(t).rows.iter().map(|r| r.alt).collect::<Vec<_>>();
    assert_eq!(alts(1500), vec![false, true]);
    assert_eq!(alts(2500), vec![true, false]);
    assert_eq!(alts(3500), vec![false]);
    let json = serde_json::to_value(x.scene_at(2500)).unwrap();
    assert_eq!(json["rows"][0]["alt"], true);
    assert!(json["rows"][1].get("alt").is_none());
}

fn opts_flow(flow: Flow, lines: usize) -> Options {
    Options {
        flow,
        lines,
        ..opts()
    }
}

fn texts(s: &Scene) -> Vec<String> {
    s.rows
        .iter()
        .map(|r| {
            r.units
                .iter()
                .flat_map(|u| u.runs.iter())
                .map(|r| r.text.as_str())
                .collect()
        })
        .collect()
}

#[test]
fn slots_replace_the_finished_cell_and_keep_the_other() {
    // 固定位置輪替：A 開始唱時 A、B；B 開始唱時 C、B（A 那一格換成 C，B 不動）
    let d = doc("[00:01.00]A\n[00:02.00]B\n[00:03.00]C\n[00:04.00]D\n");
    let x = Display::build(&d, &opts_flow(Flow::Slots, 2));
    assert_eq!(texts(&x.scene_at(500)), vec!["A", "B"]);
    assert_eq!(texts(&x.scene_at(1500)), vec!["A", "B"]);
    assert_eq!(texts(&x.scene_at(2500)), vec!["C", "B"]);
    assert_eq!(texts(&x.scene_at(3500)), vec!["C", "D"]);
    let s = x.scene_at(2500);
    assert_eq!(
        s.rows.iter().map(|r| (r.cell, r.alt)).collect::<Vec<_>>(),
        vec![(Some(0), false), (Some(1), true)]
    );
    assert!(s.rows.iter().all(|r| r.role == "main"));
    // 三格
    let x = Display::build(&d, &opts_flow(Flow::Slots, 3));
    assert_eq!(texts(&x.scene_at(1500)), vec!["A", "B", "C"]);
    assert_eq!(texts(&x.scene_at(2500)), vec!["D", "B", "C"]);
    // 捲動的顯示行數
    let x = Display::build(&d, &opts_flow(Flow::Scroll, 3));
    assert_eq!(texts(&x.scene_at(2500)), vec!["B", "C", "D"]);
    assert_eq!(roles(&x.scene_at(2500)), vec!["main", "next", "next"]);
}

#[test]
fn slots_show_the_next_lines_when_an_interlude_starts() {
    // 間奏（行前的空白超過門檻）：一開始就換成接下來的幾組；小空檔等下一行開始才換
    let d = doc("[00:01.00]A\n[00:02.00]B\n[00:02.50]\n[00:20.00]C\n[00:21.00]D\n[00:22.00]E\n");
    let o = Options {
        countdown_gap_ms: Some(5000),
        ..opts_flow(Flow::Slots, 2)
    };
    let x = Display::build(&d, &o);
    assert_eq!(texts(&x.scene_at(2200)), vec!["C", "B"]);
    // B 唱完（行尾 2.5 秒）之後是 17.5 秒的間奏：C、D 先擺好
    assert_eq!(texts(&x.scene_at(3000)), vec!["C", "D"]);
    assert_eq!(texts(&x.scene_at(20500)), vec!["C", "D"]);
    assert_eq!(texts(&x.scene_at(21500)), vec!["E", "D"]);
    assert!(x.scene_at(3000).valid_from >= 2500);
}

#[test]
fn slots_pad_every_cell_to_the_same_rows() {
    // 每一格的列數一樣（這首最高的一組）：有翻譯的行與沒翻譯的行換來換去時，其他格不跳動
    let mut d = doc("[00:01.00]A\n[00:02.00]B\n[00:03.00]C\n");
    let mut tr = d.tracks[0].clone();
    tr.role = TrackRole::Translation;
    tr.lines.truncate(1);
    d.tracks.push(tr);
    let x = Display::build(&d, &opts_flow(Flow::Slots, 2));
    let s = x.scene_at(1500);
    let per_cell = |c| s.rows.iter().filter(|r| r.cell == Some(c)).count();
    assert_eq!(per_cell(0), per_cell(1));
}

#[test]
fn slots_countdown_names_the_cell_that_starts_next() {
    // 固定位置輪替：倒數畫在要開始唱的那一格上方（看不出是哪一行要開唱）
    let d = doc("[00:01.00]A\n[00:02.00]B\n[00:02.50]\n[00:20.00]C\n[00:21.00]D\n");
    let o = Options {
        countdown_gap_ms: Some(5000),
        ..opts_flow(Flow::Slots, 2)
    };
    let x = Display::build(&d, &o);
    // C 是第 2 組（0 起算）→ 第 0 格；前奏的倒數給 A（第 0 格）
    let cd = x.scene_at(18500).countdown.unwrap();
    assert_eq!((cd.end, cd.cell), (20000, Some(0)));
    // 捲動時不帶格子
    let x = Display::build(
        &d,
        &Options {
            countdown_gap_ms: Some(5000),
            ..opts()
        },
    );
    assert_eq!(x.scene_at(18500).countdown.unwrap().cell, None);
}

fn hints() -> Hints {
    Hints {
        intro: vec!["IN".to_owned()],
        interlude: vec!["MID1".to_owned(), "MID2".to_owned()],
        outro: vec!["OUT".to_owned()],
    }
}

#[test]
fn scroll_shows_the_hint_for_intro_interlude_and_outro() {
    // 前奏（第一句 6 秒）、間奏（空白行＋6 秒以上）、尾奏（最後一句之後有空白行）
    let d = doc(
        "[00:06.00]A\n[00:07.00]B\n[00:08.00]\n[00:20.00]C\n[00:21.00]D\n[00:21.50]\n[00:30.00]E\n[00:31.00]\n",
    );
    let o = Options {
        hints: hints(),
        ..opts()
    };
    let x = Display::build(&d, &o);
    assert_eq!(texts(&x.scene_at(1000)), vec!["IN", "A"]);
    assert_eq!(roles(&x.scene_at(1000)), vec!["hint", "next"]);
    assert_eq!(texts(&x.scene_at(6500)), vec!["A", "B"]);
    assert_eq!(texts(&x.scene_at(7500)), vec!["B", "C"]);
    assert_eq!(texts(&x.scene_at(9000)), vec!["MID1", "C"]);
    assert_eq!(x.scene_at(9000).valid_from, 8000);
    assert_eq!(texts(&x.scene_at(20500)), vec!["C", "D"]);
    // 空白行、但只有 8.5 秒 → 8.5 秒達到門檻（5 秒）：第二次間奏用第二句
    assert_eq!(texts(&x.scene_at(25000)), vec!["MID2", "E"]);
    assert_eq!(texts(&x.scene_at(40000)), vec!["OUT"]);
    // 交錯：間奏的提示靠唱完的那一句那一邊，前奏靠右
    assert!(x.scene_at(1000).rows[0].alt);
    assert!(x.scene_at(9000).rows[0].alt);
    // 沒有提示的文字時照舊
    let x = Display::build(&d, &opts());
    assert_eq!(texts(&x.scene_at(9000)), vec!["B", "C"]);
    assert_eq!(texts(&x.scene_at(1000)), vec!["A", "B"]);
}

#[test]
fn a_long_gap_without_a_blank_line_is_not_an_interlude() {
    // I-1：要有空白行而且達到門檻（明寫的行尾之後空很久、但沒有空白行 → 不算）
    let d = doc("[00:01.00]<00:01.00>A<00:01.50>\n[00:20.00]B\n[00:21.00]C\n");
    let o = Options {
        hints: hints(),
        ..opts_flow(Flow::Slots, 2)
    };
    let x = Display::build(&d, &o);
    assert_eq!(texts(&x.scene_at(5000)), vec!["A", "B"]);
    // 短的空白行（不到門檻）只當行尾
    let d = doc("[00:01.00]A\n[00:02.00]\n[00:04.00]B\n");
    let x = Display::build(
        &d,
        &Options {
            hints: hints(),
            ..opts()
        },
    );
    assert_eq!(texts(&x.scene_at(3000)), vec!["A", "B"]);
    // 門檻可以改
    let x = Display::build(
        &d,
        &Options {
            hints: hints(),
            interlude_gap_ms: 1500,
            ..opts()
        },
    );
    assert_eq!(texts(&x.scene_at(3000)), vec!["MID1", "B"]);
}

#[test]
fn slots_put_the_hint_in_the_finished_cell() {
    // 間奏：唱完的那一格是提示、其他格是接下來的幾句；下一句開始時提示那一格才換成後面那一句
    let d = doc("[00:01.00]A\n[00:02.00]B\n[00:02.50]\n[00:20.00]C\n[00:21.00]D\n[00:22.00]E\n");
    let o = Options {
        hints: hints(),
        interlude_gap_ms: 5000,
        countdown_gap_ms: Some(5000),
        ..opts_flow(Flow::Slots, 2)
    };
    let x = Display::build(&d, &o);
    // B 在第 1 格；間奏時第 1 格是提示、第 0 格是 C
    let s = x.scene_at(3000);
    assert_eq!(texts(&s), vec!["C", "MID1"]);
    assert_eq!(s.rows[1].role, "hint");
    assert_eq!(s.rows[1].cell, Some(1));
    assert_eq!(texts(&x.scene_at(20500)), vec!["C", "D"]);
    // 每一格一樣高
    let s = x.scene_at(3000);
    let per_cell = |c| s.rows.iter().filter(|r| r.cell == Some(c)).count();
    assert_eq!(per_cell(0), per_cell(1));
    // 前奏（第一句之前 1 秒，不到門檻）沒有提示；第一句晚一點時最後一格是提示
    assert_eq!(texts(&x.scene_at(500)), vec!["A", "B"]);
    let d = doc("[00:08.00]A\n[00:09.00]B\n[00:10.00]C\n");
    let x = Display::build(&d, &o);
    assert_eq!(texts(&x.scene_at(1000)), vec!["A", "IN"]);
    assert_eq!(texts(&x.scene_at(8500)), vec!["A", "B"]);
}

#[test]
fn outro_needs_room_left_in_the_song() {
    // 尾奏：知道曲長、最後一句之後剩下不到門檻時不算
    let d = doc("[00:01.00]A\n[00:02.00]\n");
    let o = Options {
        hints: hints(),
        ctx: TimeContext::with_audio(4_000),
        ..opts()
    };
    assert_eq!(texts(&Display::build(&d, &o).scene_at(3000)), vec!["A"]);
    let o = Options {
        hints: hints(),
        ctx: TimeContext::with_audio(60_000),
        ..opts()
    };
    assert_eq!(texts(&Display::build(&d, &o).scene_at(3000)), vec!["OUT"]);
}

#[test]
fn marked_blank_lines_override_the_threshold() {
    // 這一首的例外：空白行標「是」不看門檻、標「不是」不算；尾奏標「是」不看剩下多少
    let d = doc("[00:01.00]A\n[00:02.00]\n[00:04.00]B\n[00:20.00]\n[00:30.00]C\n[00:31.00]\n");
    let blank = |k: usize| d.tracks[0].lines[k].id;
    let mark = |pairs: &[(usize, bool)]| Options {
        hints: hints(),
        ctx: TimeContext::with_audio(32_000),
        interlude_marks: pairs.iter().map(|&(k, b)| (blank(k), b)).collect(),
        ..opts()
    };
    let x = Display::build(&d, &mark(&[]));
    assert_eq!(texts(&x.scene_at(3000)), vec!["A", "B"]);
    assert_eq!(texts(&x.scene_at(25_000)), vec!["MID1", "C"]);
    assert_eq!(texts(&x.scene_at(31_500)), vec!["C"]);
    let x = Display::build(&d, &mark(&[(1, true), (3, false), (5, true)]));
    assert_eq!(texts(&x.scene_at(3000)), vec!["MID1", "B"]);
    assert_eq!(texts(&x.scene_at(25_000)), vec!["B", "C"]);
    assert_eq!(texts(&x.scene_at(31_500)), vec!["OUT"]);
    // 不是空白行的 id 不影響
    let x = Display::build(&d, &mark(&[(0, false), (2, false)]));
    assert_eq!(texts(&x.scene_at(25_000)), vec!["MID1", "C"]);
}

#[test]
fn leading_stall_characters_light_up_at_the_unit_start() {
    // P-1：單位開頭的括號在單位開始的那一刻直接亮，從第一個發聲字開始掃；半形的 < 不碰
    let d = doc("[00:01.00]<00:01.00>ア<00:02.00>（クケ<00:03.00>コ<00:04.00>\n");
    let x = Display::build(&d, &opts());
    let u = &x.scene_at(2500).rows[0].units;
    assert_eq!(
        u.iter().map(text).collect::<Vec<_>>(),
        vec!["ア", "（", "クケ", "コ"]
    );
    assert_eq!((u[1].start, u[1].end), (Some(2000), Some(2000)));
    assert_eq!((u[2].start, u[2].end), (Some(2000), Some(3000)));
    assert_eq!(stall_head("<x"), 0);
    assert_eq!(stall_head("[x"), 0);
    assert_eq!(stall_head("、"), 0);
    assert_eq!(stall_head(" 「x"), " 「".len());
    // 照檔案原樣（安全呈現關）時不切
    let x = Display::build(
        &d,
        &Options {
            stall: None,
            ..opts()
        },
    );
    assert_eq!(x.scene_at(2500).rows[0].units.len(), 3);
}

/// 演唱者的標示（singer-display §4）：三行，甲唱兩句、乙一句、最後一句甲乙一起。
fn singers_doc() -> (Document, [Id; 3]) {
    use crate::ir::{Singer as IrSinger, SingerKind};
    let mut d = doc(
        "[00:01.00]<00:01.00>あ<00:01.50>\n[00:02.00]<00:02.00>い<00:02.50>\n[00:03.00]<00:03.00>う<00:03.50>\n[00:04.00]<00:04.00>え<00:04.50>\n",
    );
    let ids = [
        Id::new(901).unwrap(),
        Id::new(902).unwrap(),
        Id::new(903).unwrap(),
    ];
    for (i, (name, kind)) in [
        ("乙", SingerKind::Person),
        ("ＡＢＣ", SingerKind::Person),
        ("全員", SingerKind::All),
    ]
    .into_iter()
    .enumerate()
    {
        d.singers.push(IrSinger {
            id: ids[i],
            name: name.into(),
            reading: None,
            color: None,
            kind,
        });
    }
    // 乙（ids[0]）只唱第 2 句；ＡＢＣ（ids[1]）唱第 1、3 句 → ＡＢＣ 是第一位
    let lines = &mut d.tracks[0].lines;
    lines[0].singers = vec![ids[1]];
    lines[1].singers = vec![ids[0]];
    lines[2].singers = vec![ids[1], ids[0]];
    lines[3].singers = vec![ids[2]];
    (d, ids)
}

fn with_singers(o: Singers) -> Options {
    Options {
        singers: Some(o),
        ..opts()
    }
}

#[test]
fn singers_get_plates_colors_and_the_chorus_color() {
    let (d, _) = singers_doc();
    let o = Singers {
        first: "#f4511e".into(),
        ..Singers::default()
    };
    let x = Display::build(&d, &with_singers(o.clone()));
    // 第 1 句：唱最多句的 ＡＢＣ 是第一位 → 已唱色＝你的已唱色
    let r = &x.scene_at(1_200).rows[0];
    assert_eq!(
        r.plates,
        vec![Plate {
            name: "ＡＢＣ".into(),
            color: "#f4511e".into(),
            runs: r.plates[0].runs.clone(),
            ruby: Vec::new(),
        }]
    );
    assert_eq!(r.sung.as_deref(), Some("#f4511e"));
    // 第 2 句：乙 → 色盤的第一個和已唱色分得開的
    let r = &x.scene_at(2_200).rows[0];
    assert_eq!(r.plates.len(), 1);
    assert_ne!(r.plates[0].color, "#f4511e");
    let b = r.plates[0].color.clone();
    // 第 3 句：兩位一起 → 各自的名牌、已唱色用合唱色
    let r = &x.scene_at(3_200).rows[0];
    assert_eq!(
        r.plates
            .iter()
            .map(|p| p.color.as_str())
            .collect::<Vec<_>>(),
        vec!["#f4511e", b.as_str()]
    );
    assert_eq!(r.sung.as_deref(), Some(o.chorus.as_str()));
    // 第 4 句：全員 → 合唱色
    let r = &x.scene_at(4_200).rows[0];
    assert_eq!(r.plates[0].color, o.chorus);
    // 合成一個名牌
    let x = Display::build(
        &d,
        &with_singers(Singers {
            merged: true,
            ..o.clone()
        }),
    );
    let r = &x.scene_at(3_200).rows[0];
    assert_eq!(
        r.plates,
        vec![Plate {
            name: "ＡＢＣ・乙".into(),
            color: o.chorus.clone(),
            runs: r.plates[0].runs.clone(),
            ruby: Vec::new(),
        }]
    );
    // 只有名牌：已唱色照角色；只用顏色：沒有名牌
    let r = Display::build(
        &d,
        &with_singers(Singers {
            style: SingerStyle::Plate,
            ..o.clone()
        }),
    )
    .scene_at(1_200)
    .rows[0]
        .clone();
    assert!(r.sung.is_none() && !r.plates.is_empty());
    let r = Display::build(
        &d,
        &with_singers(Singers {
            style: SingerStyle::Color,
            ..o.clone()
        }),
    )
    .scene_at(1_200)
    .rows[0]
        .clone();
    assert!(r.sung.is_some() && r.plates.is_empty());
    // 照原文字：句首放回「名字：」，和第一個單位同時掃
    let r = Display::build(
        &d,
        &with_singers(Singers {
            style: SingerStyle::Text,
            ..o.clone()
        }),
    )
    .scene_at(1_200)
    .rows[0]
        .clone();
    assert_eq!(text(&r.units[0]), "ＡＢＣ：");
    assert_eq!(r.units[0].start, r.units[1].start);
    // 名字 → 顏色表：不分全形半形、大小寫
    let mut table = std::collections::BTreeMap::new();
    table.insert(singers::name_key("abc"), "#123456".to_string());
    let r = Display::build(&d, &with_singers(Singers { table, ..o.clone() }))
        .scene_at(1_200)
        .rows[0]
        .clone();
    assert_eq!(r.plates[0].color, "#123456");
    // 沒有開演唱者標示：照舊
    let r = &Display::build(&d, &opts()).scene_at(1_200).rows[0];
    assert!(r.plates.is_empty() && r.sung.is_none());
}

#[test]
fn a_single_singer_is_not_marked_unless_asked() {
    let (mut d, ids) = singers_doc();
    for l in &mut d.tracks[0].lines {
        l.singers = vec![ids[1]];
    }
    let r = &Display::build(&d, &with_singers(Singers::default()))
        .scene_at(1_200)
        .rows[0];
    assert!(r.plates.is_empty() && r.sung.is_none());
    let r = &Display::build(
        &d,
        &with_singers(Singers {
            single: true,
            ..Singers::default()
        }),
    )
    .scene_at(1_200)
    .rows[0];
    assert_eq!(r.plates.len(), 1);
}

#[test]
fn the_palette_skips_colors_close_to_the_first_and_the_chorus() {
    assert_eq!(singers::name_key(" Ａ・b "), singers::name_key("a･B"));
    let o = Singers {
        first: "#3d8bfd".into(),
        ..Singers::default()
    };
    let (d, ids) = singers_doc();
    let x = Display::build(&d, &with_singers(o));
    let r = &x.scene_at(2_200).rows[0];
    let _ = ids;
    // 藍色的已唱色：色盤裡的藍被跳過
    assert_ne!(r.plates[0].color, "#3d8bfd");
}

#[test]
fn recognized_prefixes_become_plates() {
    // 「名字：」前綴辨識出來的演唱者（沒有顏色）也有名牌與顏色（singer-display §1 的問題 2）
    let text = "[00:01.00]甲：<00:01.00>あ<00:01.50>い<00:02.00>\n[00:03.00]乙：<00:03.00>う<00:03.50>え<00:04.00>\n[00:05.00]甲：<00:05.00>お<00:05.50>か<00:06.00>\n";
    let mut read =
        lrc_read::read(text.as_bytes(), FormatId::A2, &ReadOptions::default()).expect("讀得了");
    let o = crate::recognize::Options {
        prefix: true,
        ..crate::recognize::Options::default()
    };
    crate::recognize::run(&mut read.document, &read.origins, &o);
    let d = read.document;
    assert_eq!(d.singers.len(), 2, "{:?}", d.singers);
    let x = Display::build(
        &d,
        &with_singers(Singers {
            first: "#f4511e".into(),
            ..Singers::default()
        }),
    );
    let r = &x.scene_at(1_200).rows[0];
    assert_eq!(r.plates.len(), 1);
    assert_eq!(r.plates[0].name, "甲");
    assert_eq!(r.sung.as_deref(), Some("#f4511e"));
    assert_eq!(text_of_row(r), "あい");
}

fn text_of_row(r: &Row) -> String {
    r.units.iter().map(text).collect()
}

/// 管理演唱者的顏色欄：每位的顏色從哪來；沒唱到的不在裡面。
#[test]
fn singer_color_sources_for_the_manage_dialog() {
    use singers::{Resolved, Source};
    let (mut d, ids) = singers_doc();
    d.singers.push(crate::ir::Singer {
        id: Id::new(904).unwrap(),
        name: "丙".into(),
        reading: None,
        color: None,
        kind: crate::ir::SingerKind::Person,
    });
    let o = Singers::default();
    let r = Resolved::build(&d, &o);
    assert_eq!(r.sources.get(&ids[1]), Some(&Source::First));
    assert_eq!(r.sources.get(&ids[0]), Some(&Source::Palette(1)));
    assert_eq!(r.sources.get(&ids[2]), Some(&Source::Chorus));
    assert_eq!(r.sources.get(&Id::new(904).unwrap()), None);
    // 名字 → 顏色表＞自動；演唱者表裡設的＞名字 → 顏色表
    let mut table = std::collections::BTreeMap::new();
    table.insert(singers::name_key("乙"), "#123456".to_string());
    table.insert(singers::name_key("全員"), "#654321".to_string());
    d.singers[2].color = Some("#ABCDEF".into());
    let r = Resolved::build(&d, &Singers { table, ..o });
    assert_eq!(r.sources.get(&ids[0]), Some(&Source::Table));
    assert_eq!(r.by_id[&ids[0]].1, "#123456");
    assert_eq!(r.sources.get(&ids[2]), Some(&Source::Own));
    assert_eq!(r.by_id[&ids[2]].1, "#abcdef");
}

/// 點一下對齊：照畫面上的時間找最近的一句開頭，偏移＝按下時歌曲的位置－那一句的開頭。
#[test]
fn align_offset_picks_the_nearest_line_start() {
    let d = doc("[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>
[00:03.00]<00:03.00>う<00:03.50>え<00:04.00>
         [00:20.00]<00:20.00>お<00:21.00>
");
    let x = Display::build(&d, &opts());
    // 第 2 行（3.000）在歌曲 3.150 時才唱出來：偏移 0 → 150（歌詞延後 150 ms）
    assert_eq!(x.align_offset(3_150, 0), Some((3_000, 150)));
    // 本來就偏 +200：畫面上的時間 2.950，最近的還是 3.000 → 偏移 150
    assert_eq!(x.align_offset(3_150, 200), Some((3_000, 150)));
    // 早按（歌詞還沒到）：偏移是負的
    assert_eq!(x.align_offset(2_900, 0), Some((3_000, -100)));
    // 兩句一樣近時取後面那一句（1.000 與 3.000 的正中間）
    assert_eq!(x.align_offset(2_000, 0), Some((3_000, -1_000)));
    // 長間奏的正中間：前後 8 秒內都沒有句子開頭
    assert_eq!(x.align_offset(11_500, 0), None);
    // 前奏中、離第一句還很遠
    assert_eq!(
        Display::build(
            &doc("[00:30.00]<00:30.00>か<00:31.00>
"),
            &opts()
        )
        .align_offset(5_000, 0),
        None
    );
}

/// 段落標題不顯示（演唱者已經套到後面的行）；對照檔裡照抄兩次的製作資訊只顯示一次。
#[test]
fn section_titles_are_hidden_and_copied_credits_show_once() {
    let mut d = doc(
        "[00:01.00][Verse 1: 甲 & 乙]\n[00:03.00]一\n[00:06.00]歌手：甲\n[00:06.00]歌手：甲\n[00:09.00]二\n",
    );
    let ids: Vec<_> = d.tracks[0].lines.iter().map(|l| l.id).collect();
    assert_eq!(ids.len(), 5);
    d.tracks[0].lines[0].marks.info = true;
    d.tracks[0].lines[2].marks.info = true;
    let on = Options {
        credits: true,
        simultaneous: true,
        ..opts()
    };
    let show = Display::build(&d, &on);
    for ms in [500, 1_500, 3_500, 6_500, 9_500] {
        let s = show.scene_at(ms);
        assert!(s.rows.iter().all(|r| r.line != ids[0]), "{ms}：標題不顯示");
        assert!(
            s.rows.iter().all(|r| r.line != ids[3]),
            "{ms}：照抄的那一行不顯示"
        );
    }
    assert!(show.scene_at(6_500).rows.iter().any(|r| r.line == ids[2]));
}

#[test]
fn info_lines_carry_credit_plates_and_lyrics_do_not() {
    let mut d = doc("[00:01.00]作詞：甲・乙　作曲：丙\n[00:03.00]曲がり角\n");
    d.tracks[0].lines[0].marks.info = true;
    let on = Options {
        credits: true,
        ..opts()
    };
    let s = Display::build(&d, &on).scene_at(1500);
    let info = s
        .rows
        .iter()
        .find(|r| r.line == d.tracks[0].lines[0].id)
        .expect("資訊行");
    let icons: Vec<&str> = info.credits.iter().map(|c| c.icon).collect();
    assert_eq!(icons, vec!["pen", "note"]);
    assert_eq!(info.credits[0].label, "作詞");
    assert_eq!(info.credits[0].names.len(), 1, "「・」不切");
    assert!(!info.units.is_empty(), "舊的畫面端照原文顯示");
    // 連起來的標籤只畫一張；聲優每一位一張
    let mut d2 = doc("[00:01.00]作曲・編曲：甲\n[00:02.00]ユイ(CV:乙)、ミオ(CV:丙)\n");
    for l in &mut d2.tracks[0].lines {
        l.marks.info = true;
    }
    let s2 = Display::build(&d2, &on).scene_at(1500);
    let count = |k: usize| {
        s2.rows
            .iter()
            .find(|r| r.line == d2.tracks[0].lines[k].id)
            .map_or(0, |r| r.credits.len())
    };
    assert_eq!((count(0), count(1)), (1, 2));
    let lyric = s
        .rows
        .iter()
        .find(|r| r.line == d.tracks[0].lines[1].id)
        .expect("歌詞行");
    assert!(lyric.credits.is_empty());
    // 關掉時沒有名牌資料
    let off = Display::build(&d, &opts()).scene_at(1500);
    assert!(off.rows.iter().all(|r| r.credits.is_empty()));
}
