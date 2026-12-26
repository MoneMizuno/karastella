//! ASS：同一組裡同一個樣式有好幾行時，後面的跟著第一行的去處，但不能拿第一行的對齊結果來用（文字不同）。
#![allow(clippy::unwrap_used)]

use karastella_core::formats::{FormatId, read::ReadOptions, read_as};
use karastella_core::recognize;

/// 隨機產生的檔縮到最小：以前會超出這一行的長度而中止。
#[test]
fn a_following_row_does_not_reuse_the_alignment_of_the_first() {
    let ass = "[Events]
Dialogue: 0,0:00:02.00,0:00:05.00,Default,A,0,0,0,,A：{\\kf300}@Ruby6=咲,さ,,
Dialogue: 0,0:00:02.00,0:00:05.00,Default-kana,A,0,0,0,,{\\kf0}A：@{\\kf300}Ruby6=さ,さ,,
Dialogue: 0,0:00:02.00,0:00:05.00,Default,A,0,0,0,,A：{\\kf0}A：{\\kf0}A：{\\kf0}A：{\\kf300}@Ruby6=咲,さ,,
Dialogue: 0,0:00:02.00,0:00:05.00,Default-kana,A,0,0,0,,{\\kf0}A：A：{\\kf0}A：{\\kf0}A：{\\kf300}@Ruby6=さ,さ,,
Dialogue: 0,0:00:03.12,0:00:04.00,Default,A,0,0,0,,A：{\\kf88}@Ruby6=咲,さ,,
Dialogue: 0,0:00:03.12,0:00:05.00,Default-kana,A,0,0,0,,{\\kf188}A：@Ruby6=さ,さ,,
";
    let mut r = read_as(FormatId::Ass, ass.as_bytes(), &ReadOptions::default())
        .unwrap()
        .unwrap();
    let opts = recognize::Options {
        split: true,
        layers: true,
        ..recognize::Options::default()
    };
    recognize::run(&mut r.document, &r.origins, &opts);
    // 標上去的讀音都是假名行裡有的字
    for t in &r.document.tracks {
        for x in t
            .lines
            .iter()
            .flat_map(|l| &l.words)
            .flat_map(|w| &w.readings)
        {
            assert!("A：A：A：A：@Ruby6=さ,さ,,".contains(&x.text), "{}", x.text);
        }
    }
}
