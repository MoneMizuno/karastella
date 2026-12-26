//! 字元類別樣本（char-classes §11）：逐字的黃金表與必測的情況；文字都是自己造的，不是歌詞。
//! 升版 Unicode 或改清單時，這裡沒過的逐項審（§2.3）。

use karastella_core::chars::{Class, Letter, class_of, classes};
use karastella_core::segment::{Rules, Sound, all_silent, anchors, segment, sounds};

const KANA: Class = Class::Letter(Letter::Kana);
const HAN: Class = Class::Letter(Letter::Han);

fn cut_with(text: &str, rules: &Rules) -> Vec<String> {
    segment(text, rules)
        .into_iter()
        .map(|r| text[r].to_string())
        .collect()
}

fn cut(text: &str) -> Vec<String> {
    cut_with(text, &Rules::default())
}

/// `text` 裡 `c` 開頭的那一個字在停留規則裡是哪一種。
fn sound(text: &str, c: char) -> Sound {
    let at = text.find(c).expect("樣本裡有這個字");
    sounds(text)
        .into_iter()
        .find(|x| x.0 == at)
        .expect("是一個字的開頭")
        .1
}

fn range(a: u32, b: u32) -> String {
    (a..=b).filter_map(char::from_u32).collect()
}

/// 小書き假名總表（§4.1）：（字, 數量, 併前的開關關掉時的規則；None＝一律不併）。
fn small_kana() -> Vec<(String, usize, Option<Rules>)> {
    let on = Rules::default;
    vec![
        (
            "っッｯ".into(),
            3,
            Some(Rules {
                sokuon: false,
                ..on()
            }),
        ),
        (
            "ゃゅょャュョｬｭｮゎヮ\u{1B132}\u{1B155}".into(),
            13,
            Some(Rules {
                youon: false,
                ..on()
            }),
        ),
        (
            "ぁぃぅぇぉァィゥェォｧｨｩｪｫ\u{1B150}\u{1B151}\u{1B152}\u{1B164}\u{1B165}\u{1B166}"
                .into(),
            21,
            Some(Rules {
                small_vowel: false,
                ..on()
            }),
        ),
        (
            range(0x31F0, 0x31FF) + "\u{1B167}",
            17,
            Some(Rules {
                small_vowel: false,
                ..on()
            }),
        ),
        ("ヵヶゕゖ".into(), 4, None),
    ]
}

#[test]
fn all_58_small_kana_attach_as_listed() {
    let groups = small_kana();
    assert_eq!(groups.iter().map(|g| g.1).sum::<usize>(), 58);
    for (chars, n, off) in groups {
        assert_eq!(chars.chars().count(), n, "{chars}");
        for c in chars.chars() {
            assert_eq!(class_of(c), Some(KANA), "U+{:04X}", u32::from(c));
            let text = format!("か{c}");
            let apart = vec!["か".to_string(), c.to_string()];
            match &off {
                Some(rules) => {
                    assert_eq!(cut(&text), [text.as_str()], "U+{:04X}", u32::from(c));
                    assert_eq!(cut_with(&text, rules), apart, "U+{:04X}", u32::from(c));
                }
                None => assert_eq!(cut(&text), apart, "U+{:04X}", u32::from(c)),
            }
        }
    }
}

/// 被清單點名的字與每個屬性類別的代表字，逐字的類別（§3、§5、§7）。
#[test]
fn golden_table_of_character_classes() {
    let other = |s| Class::Letter(Letter::Other(s));
    let table: [(&str, Class); 12] = [
        ("あゟゝゞアヿヽヾーｱｰ", KANA),
        ("漢々〆〇〻〡〸", HAN),
        ("한ㄱᄀﾡ", Class::Letter(Letter::Hangul)),
        ("aZéＡªﬁ", Class::Letter(Letter::Latin)),
        ("жЯ", other("Cyrillic")),
        ("αΩ", other("Greek")),
        ("7７①²½Ⅳⅳ", Class::Number),
        // 標點（含開頭類）
        (
            "、。，．！？・･…—―－「」『』（）(){}[]\"'’‘“”-‐‑·",
            Class::Neutral,
        ),
        // 符號
        ("＜＞<>＝+~♪♫★●$゛゜©", Class::Neutral),
        // 直書用的踊り字：清單指定為 N
        ("〱〲〳〴〵", Class::Neutral),
        // 空白
        (
            "\u{20}\t\n\r\u{3000}\u{A0}\u{2000}\u{200A}\u{202F}\u{205F}\u{2028}\u{2029}",
            Class::Neutral,
        ),
        // 看不見的字（含諺文的填充字）
        (
            "\u{200B}\u{200D}\u{2060}\u{FEFF}\u{202E}\u{7}\u{3164}\u{FFA0}\u{115F}\u{1160}",
            Class::Neutral,
        ),
    ];
    for (chars, want) in table {
        for c in chars.chars() {
            assert_eq!(class_of(c), Some(want), "U+{:04X} {c}", u32::from(c));
        }
    }
    // 組合符號與濁點跟著前一個字；孤立的當符號
    for mark in ['\u{301}', '\u{3099}', '\u{309A}', '\u{FF9E}', '\u{FF9F}'] {
        assert_eq!(
            classes(&format!("カ{mark}"))[1],
            KANA,
            "U+{:04X}",
            u32::from(mark)
        );
        assert_eq!(
            classes(&mark.to_string())[0],
            Class::Neutral,
            "U+{:04X}",
            u32::from(mark)
        );
        assert_eq!(
            cut(&format!("{mark}あ")),
            [format!("{mark}あ")],
            "U+{:04X}",
            u32::from(mark)
        );
    }
}

#[test]
fn long_vowel_marks_depend_on_position() {
    for bar in ['ー', 'ｰ'] {
        assert_eq!(
            cut(&format!("か{bar}い")),
            [format!("か{bar}"), "い".into()]
        );
        assert_eq!(sound(&format!("か{bar}"), bar), Sound::Voiced);
    }
    for t in ['〜', '～'] {
        // 緊接在假名、漢字、長音後面＝長音；連續兩個以上照第一個
        for before in ["か", "空", "かー"] {
            let text = format!("{before}{t}い");
            assert_eq!(cut(&text), [format!("{before}{t}"), "い".into()]);
            assert_eq!(sound(&text, t), Sound::Voiced);
        }
        assert_eq!(cut(&format!("か{t}{t}{t}")).len(), 1);
        // 行首、空白、標點、拉丁字母後面＝符號
        for before in ["", "か ", "か、", "go"] {
            assert_eq!(
                sound(&format!("{before}{t}い"), t),
                Sound::Symbol,
                "{before}{t}"
            );
        }
    }
    // 其他橫線、半形波浪號一律不是長音
    for c in ['—', '―', '－', '~'] {
        assert_eq!(sound(&format!("か{c}い"), c), Sound::Symbol, "{c}");
    }
}

#[test]
fn clusters_are_one_character() {
    // 半形片假名＋半形濁點、異體字選擇符、組合用濁點
    assert_eq!(cut("ｶﾞﾊﾟ"), ["ｶﾞ", "ﾊﾟ"]);
    assert_eq!(cut("辻\u{E0100}さん"), ["辻\u{E0100}", "さ", "ん"]);
    assert_eq!(sound("辻\u{E0100}", '辻'), Sound::Voiced);
    assert_eq!(cut("か\u{3099}っ"), ["か\u{3099}っ"]);
    // 寫出來的濁點記號是符號：附著前一個
    assert_eq!(cut("あ゛い"), ["あ゛", "い"]);
    assert_eq!(sound("あ゛", '゛'), Sound::Symbol);
    // emoji 序列（ZWJ、膚色、旗子、keycap、VS16）整個是一個符號，附著前一個
    for e in ["👨‍👩‍👧", "👍🏽", "🇯🇵", "1️⃣", "❤️", "ℹ️"] {
        let text = format!("あ{e}い");
        assert_eq!(cut(&text), [format!("あ{e}"), "い".into()], "{e}");
        assert_eq!(sounds(&text).len(), 3, "{e}");
        assert_eq!(sounds(&text)[1].1, Sound::Symbol, "{e}");
    }
}

#[test]
fn white_space_and_invisible_characters() {
    for c in ['\u{A0}', '\u{3000}', '\t', ' ', '\u{2003}'] {
        let mid = format!("か{c}い");
        assert_eq!(
            cut(&mid),
            [format!("か{c}"), "い".into()],
            "U+{:04X}",
            u32::from(c)
        );
        assert_eq!(cut(&format!("{c}い")), [format!("{c}い")], "行首附著後一個");
        assert_eq!(cut(&format!("か{c}")), [format!("か{c}")], "行尾附著前一個");
        assert_eq!(sound(&mid, c), Sound::Space, "U+{:04X}", u32::from(c));
    }
    // 零寬空白：不佔時間，也不打斷
    assert_eq!(sound("か\u{200B}い", '\u{200B}'), Sound::Invisible);
    assert_eq!(sound("か\u{3164}い", '\u{3164}'), Sound::Invisible);
    assert_eq!(cut("か\u{200B}い"), ["か\u{200B}", "い"]);
}

#[test]
fn punctuation_inside_and_between_words() {
    for q in ['\'', '’', '-', '‐', '‑'] {
        // 拉丁詞裡：同一個單位、不停留
        let word = format!("rock{q}n");
        assert_eq!(cut(&word), [word.as_str()], "{q}");
        assert_eq!(sound(&word, q), Sound::Voiced, "{q}");
        // 詞外：一般標點
        assert_eq!(sound(&format!("か{q}い"), q), Sound::Symbol, "{q}");
        assert_eq!(sound(&format!("go {q} go"), q), Sound::Symbol, "{q}");
    }
    // 片假名之間的中點、等號算詞內；平假名、漢字之間是一般標點
    for q in ['・', '･', '＝', '゠'] {
        assert_eq!(cut(&format!("ア{q}イ")), [format!("ア{q}"), "イ".into()]);
        assert_eq!(sound(&format!("ア{q}イ"), q), Sound::Voiced, "{q}");
        assert_eq!(sound(&format!("空{q}海"), q), Sound::Symbol, "{q}");
    }
    // 開頭類附著後一個；行尾沒有後一個時附著前一個
    for (open, close) in [('＜', '＞'), ('「', '」'), ('（', '）'), ('“', '”')] {
        assert_eq!(
            cut(&format!("か{open}い{close}う")),
            ["か".to_string(), format!("{open}い{close}"), "う".into()]
        );
        assert_eq!(cut(&format!("か{open}")), [format!("か{open}")]);
    }
}

#[test]
fn numbers_and_mixed_words() {
    assert_eq!(cut("100回"), ["100", "回"]);
    assert_eq!(cut("１２時"), ["１２", "時"]);
    assert_eq!(cut("B2B"), ["B2B"]);
    assert_eq!(cut("2nd番"), ["2nd", "番"]);
    // 〇 是漢字、羅馬數字是數字
    assert_eq!(cut("〇月"), ["〇", "月"]);
    assert_eq!(cut("Ⅳ番"), ["Ⅳ", "番"]);
}

/// 起點字、終點字略過不發聲的字（IR-13）；整個都是時照第一個與最後一個字。
#[test]
fn anchors_skip_silent_characters() {
    let at = |t: &str, c: char| t.find(c).unwrap_or(0);
    // 整行當一個單位
    let ends = |t: &str| {
        let all = 0..t.len();
        anchors(t, std::slice::from_ref(&all))
    };
    let t = "「か、い」！";
    assert_eq!(ends(t), [(at(t, 'か'), at(t, 'い'))]);
    let t = "「…」";
    assert!(all_silent(t, &(0..t.len())));
    assert_eq!(ends(t), [(0, at(t, '」'))]);
    // 接在假名後面的波浪號是長音：可以是終點字
    let t = "か〜！";
    assert_eq!(ends(t), [(0, at(t, '〜'))]);
}
