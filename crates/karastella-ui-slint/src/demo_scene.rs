//! 設定畫面開著、沒有歌詞時顯示的示範文字（design/lyrics-ui §3「預覽」；Qt 版 `settings_dialog.demo_scene` 同一段）：
//! 固定的字，不是歌詞。含假名、漢字、拉丁字母、ルビ、同時歌詞與翻譯行，各角色的字型與顏色都看得到。

use karastella_core::display::{Reserve, Row, Ruby, RubySeg, Run, Scene, Unit};
use karastella_core::fontrun::Font;
use karastella_core::ir::Id;

fn run(text: &str, font: Font) -> Run {
    Run {
        text: text.to_string(),
        font,
    }
}

/// 一個單位；`ruby`＝（讀音, 這一列從第幾個碼元到第幾個）。
fn unit(
    text: &str,
    font: Font,
    span: Option<(i64, i64)>,
    ruby: Option<(&str, usize, usize)>,
) -> Unit {
    Unit {
        start: span.map(|x| x.0),
        end: span.map(|x| x.1),
        runs: vec![run(text, font)],
        ruby: ruby
            .into_iter()
            .map(|(r, from, to)| Ruby {
                from,
                to,
                runs: vec![run(r, Font::Ja)],
                segs: vec![RubySeg {
                    text: r.to_string(),
                    start: span.map(|x| x.0),
                    end: span.map(|x| x.1),
                }],
            })
            .collect(),
        part: None,
        emphasis: false,
    }
}

fn row(line: Id, role: &'static str, slot: Option<usize>, units: Vec<Unit>) -> Row {
    Row {
        role,
        slot,
        singer: None,
        plates: Vec::new(),
        credits: Vec::new(),
        sung: None,
        end_marker: false,
        units,
        alt: false,
        cell: None,
        line,
    }
}

/// 示範文字的畫面（停在 [`karastella_view::present::DEMO_AT_MS`] 時，前兩個字唱過、第三個唱到一半）。
#[must_use]
pub fn demo_scene() -> Option<Scene> {
    // 哪一行（畫面不用這個值）
    let line = Id::new(1)?;
    Some(Scene {
        v: 2,
        state: "lyrics",
        reserve: Reserve {
            main_reading: 0,
            ruby: 1,
            simultaneous: 1,
            simultaneous_reading: 0,
        },
        countdown: None,
        rows: vec![
            row(
                line,
                "main",
                None,
                vec![
                    unit("星", Font::Ja, Some((0, 500)), Some(("ほし", 0, 1))),
                    unit("の", Font::Ja, Some((500, 900)), None),
                    unit("歌", Font::Ja, Some((900, 1_500)), Some(("うた", 2, 3))),
                    unit(" Stella", Font::Latin, Some((1_500, 2_500)), None),
                ],
            ),
            row(
                line,
                "simultaneous",
                Some(0),
                vec![unit("ほしのうた", Font::Ja, Some((600, 1_800)), None)],
            ),
            row(
                line,
                "translation",
                None,
                vec![unit("Song of the stars", Font::Latin, None, None)],
            ),
        ],
        valid_from: i64::MIN,
        valid_until: i64::MAX,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 和正式版的示範文字同一份（`apps/karastella_lyrics/settings_dialog.py` 的 `demo_scene`）：角色、字、讀音、時間。
    #[allow(clippy::disallowed_methods)]
    #[test]
    fn same_text_as_the_qt_version() {
        let s = demo_scene().expect("固定的內容");
        let roles: Vec<&str> = s.rows.iter().map(|r| r.role).collect();
        assert_eq!(roles, ["main", "simultaneous", "translation"]);
        let text = |r: &Row| -> String {
            r.units
                .iter()
                .flat_map(|u| u.runs.iter().map(|x| x.text.as_str()))
                .collect()
        };
        assert_eq!(text(&s.rows[0]), "星の歌 Stella");
        assert_eq!(text(&s.rows[1]), "ほしのうた");
        assert_eq!(text(&s.rows[2]), "Song of the stars");
        let ruby: Vec<(usize, usize, &str)> = s.rows[0]
            .units
            .iter()
            .flat_map(|u| &u.ruby)
            .map(|r| (r.from, r.to, r.segs[0].text.as_str()))
            .collect();
        assert_eq!(ruby, [(0, 1, "ほし"), (2, 3, "うた")]);
        let py = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../apps/karastella_lyrics/settings_dialog.py"),
        )
        .expect("讀得到正式版的設定畫面");
        let demo = py
            .split("def demo_scene():")
            .nth(1)
            .and_then(|x| x.split("def role_names").next())
            .expect("示範文字那一段");
        for u in s.rows.iter().flat_map(|r| &r.units) {
            let (a, b) = (u.start, u.end);
            let n = |v: Option<i64>| v.map_or_else(|| "None".to_string(), |x| x.to_string());
            let font = match u.runs[0].font {
                Font::Latin => "latin",
                _ => "ja",
            };
            let want = format!(
                "unit(\"{}\", \"{font}\", {}, {}",
                u.runs[0].text,
                n(a),
                n(b)
            );
            assert!(demo.contains(&want), "正式版沒有這一格：{want}");
        }
    }
}
