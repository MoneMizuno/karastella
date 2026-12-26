//! 製作資訊樣式（metadata-and-info-block §2）：「標籤頭＋分隔＋值」；資訊區塊與結尾標記的辨識
//! （authoring-conventions §1、§6.1 第 2 步；metadata-and-info-block §2「資訊區塊的範圍」）。
//!
//! 自動分軌不讓符合這個樣式的行參加分組，不論資訊區塊辨識有沒有開（authoring-conventions §6.2）。
//! 標籤頭照 metadata-and-info-block §2 列出的別名；英文不分大小寫、全形照半形比（char-classes §6.3、§8）。
//! 資訊區塊與結尾標記只加行標記、只填空的結構化欄位，不改輸出（ir-reference §9：不影響 unedited）。

use unicode_normalization::UnicodeNormalization;

use super::text::{line_start, line_text};
use super::{Item, Outcome};
use crate::display::credits::{self, CreditKind};
use crate::display::singers::name_key;
use crate::ir::{Credit, CreditRole, Document, LineKind, TrackRole};
use crate::unicode::{self, General};

/// 標籤頭的別名與角色（metadata-and-info-block §2）。照順序比：一個標籤頭是另一個的開頭時，長的排在前面。
const HEADS: &[(&str, CreditRole)] = &[
    ("作詞者", CreditRole::Lyrics),
    ("作詞", CreditRole::Lyrics),
    ("作曲者", CreditRole::Music),
    ("作曲", CreditRole::Music),
    ("編曲者", CreditRole::Arrange),
    ("編曲", CreditRole::Arrange),
    // 中文檔常見的寫法；「歌手」要排在「歌」前面
    ("歌手", CreditRole::Vocal),
    ("演唱", CreditRole::Vocal),
    ("歌", CreditRole::Vocal),
    ("唄", CreditRole::Vocal),
    ("vocal", CreditRole::Vocal),
    ("lyrics", CreditRole::Lyrics),
    ("music", CreditRole::Music),
    // Source（出處）
    ("劇中歌", CreditRole::Source),
    ("挿入歌", CreditRole::Source),
    ("主題歌", CreditRole::Source),
    ("主題曲", CreditRole::Source),
    ("插曲", CreditRole::Source),
    ("片頭曲", CreditRole::Source),
    ("片尾曲", CreditRole::Source),
    ("イメージソング", CreditRole::Source),
    ("cmソング", CreditRole::Source),
    ("タイアップ", CreditRole::Source),
    // 譯者署名：其他，標籤照原文
    ("翻譯", CreditRole::Other),
    ("翻译", CreditRole::Other),
    ("譯", CreditRole::Other),
    ("訳", CreditRole::Other),
];

/// 結尾標記的詞（`[conventions] end_marker_words` 的預設，settings §8.3；「完」「結束」）。
pub const END_WORDS: &[&str] = &["終わり", "おわり", "fin", "end", "完", "結束"];

/// 比較用：全形換半形、大小寫折疊。
fn fold(s: &str) -> String {
    let w: String = s.chars().map(unicode::width_fold).collect();
    unicode::case_fold(&w)
}

/// 去掉開頭一個標籤頭，回傳（標籤頭的原文、角色、剩下的）。
fn strip_head(s: &str) -> Option<(&str, CreditRole, &str)> {
    // 照字數由長到短試（作詞者 先於 作詞）
    for (h, role) in HEADS {
        // 只看標籤那麼長：連起來的標籤很多時，每一個都數到行尾會變成平方級
        let mut at = s.char_indices().skip(h.chars().count() - 1);
        if at.next().is_none() {
            continue;
        }
        let end = at.next().map_or(s.len(), |(i, _)| i);
        if fold(&s[..end]) == *h {
            return Some((&s[..end], *role, &s[end..]));
        }
    }
    None
}

/// 拆開製作資訊樣式的一行：（各標籤頭的原文與角色、值）；不符合樣式時 None。
/// 樣式：標籤頭（可以用 `&`、`・`、`／`、`/`、`、` 接好幾個）、空白、`：` 或 `:`、空白、值（不是空的）。
#[must_use]
pub fn parse_credit(text: &str) -> Option<(Vec<(String, CreditRole)>, String)> {
    let ws = unicode::is_white_space;
    let mut s = text.trim_matches(ws);
    let mut heads = Vec::new();
    loop {
        let (head, role, rest) = strip_head(s)?;
        heads.push((head.to_string(), role));
        let rest = rest.trim_start_matches(ws);
        // 好幾個標籤頭可以用 `&`、`・`、`／`、`/`、`、` 接起來（例：「作詞・作曲・編曲者：」；PV-96）
        let joined = ['&', '＆', '・', '／', '/', '、']
            .iter()
            .find_map(|&j| rest.strip_prefix(j));
        match joined {
            Some(more) => s = more.trim_start_matches(ws),
            None => {
                s = rest;
                break;
            }
        }
    }
    let value = s
        .strip_prefix(crate::chars::PREFIX_COLONS)?
        .trim_matches(ws);
    (!value.is_empty()).then(|| (heads, value.to_string()))
}

/// 這一行的文字符合製作資訊樣式。
#[must_use]
pub fn is_credit(text: &str) -> bool {
    parse_credit(text).is_some()
}

/// 一行製作資訊寫了什麼：[`parse_credit`]，或各地的用字（一行好幾組的一組一筆）。
/// 每一筆是（各標籤頭的原文與角色、值）；曲名、專輯不是製作資訊的角色，不列。
#[must_use]
pub fn credits_of(text: &str) -> Vec<(Vec<(String, CreditRole)>, String)> {
    let parts = credits::parse_line(text);
    // 一行寫了好幾組（「作詞：甲 / 作曲：乙」）：照每一組分，不把後面的整段當成第一組的內容
    let groups = parts
        .iter()
        .flatten()
        .filter(|p| !p.label.is_empty())
        .count();
    if groups < 2
        && let Some(one) = parse_credit(text)
    {
        return vec![one];
    }
    let parts = parts.or_else(|| credits::parse_loose(text));
    let mut out: Vec<(Vec<(String, CreditRole)>, String)> = Vec::new();
    let mut label = String::new();
    for p in parts.unwrap_or_default() {
        // 連起來的標籤（作曲・編曲）：後面幾張沒有標籤字，跟著第一張
        let joined = p.label.is_empty() && !label.is_empty();
        if !joined {
            label = p.label;
        }
        let role = match p.kind {
            CreditKind::Lyrics => CreditRole::Lyrics,
            CreditKind::Music => CreditRole::Music,
            CreditKind::Arrange => CreditRole::Arrange,
            CreditKind::Vocal => CreditRole::Vocal,
            CreditKind::Source => CreditRole::Source,
            CreditKind::Title | CreditKind::Album => continue,
            _ => CreditRole::Other,
        };
        match out.last_mut() {
            Some((heads, _)) if joined => heads.push((label.clone(), role)),
            _ => out.push((vec![(label.clone(), role)], p.text)),
        }
    }
    out
}

/// 資訊區塊裡的一行像不像製作資訊。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Look {
    /// 有標籤（「作詞：甲」「Lyrics by 甲」）
    Labelled,
    /// 同一段要有別的製作資訊才算：作品的整句（「作品『X』エンディングテーマ」），與歌詞裡也會出現的標籤（「Chorus: …」）
    Support,
    /// 人名在前、標籤在後（「甲作曲」）：歌詞也可能長這樣
    Loose,
}

/// 各地的用字只在檔頭、檔尾的資訊區塊裡認：「Chorus:」「Guitar:」這類標籤在歌詞中間多半是唱的人或段落。
fn look(text: &str) -> Option<Look> {
    if is_credit(text) {
        return Some(Look::Labelled);
    }
    if let Some(parts) = credits::parse_line(text) {
        let sung = |k| {
            matches!(
                k,
                CreditKind::Chorus | CreditKind::Perform | CreditKind::Feat
            )
        };
        return Some(if parts.iter().all(|p| sung(p.kind)) {
            Look::Support
        } else {
            Look::Labelled
        });
    }
    if credits::is_work_sentence(text) {
        return Some(Look::Support);
    }
    credits::parse_loose(text).map(|_| Look::Loose)
}

/// 曲名比較用：去掉「」『』與頭尾空白、NFKC、英文不分大小寫（metadata-and-info-block §2）。
pub(crate) fn title_key(s: &str) -> String {
    let t: String = s
        .chars()
        .filter(|c| !matches!(c, '「' | '」' | '『' | '』'))
        .collect();
    let t: String = t.trim_matches(unicode::is_white_space).nfkc().collect();
    unicode::case_fold(&t)
}

/// 結尾標記比較用：拿掉頭尾的空白、標點與符號，NFKC、英文不分大小寫（authoring-conventions §1）。
pub(crate) fn end_key(s: &str) -> String {
    let edge = |c: char| {
        unicode::is_white_space(c)
            || matches!(
                unicode::general(c),
                General::Separator | General::Punctuation | General::Symbol
            )
    };
    let t: String = s.trim_matches(edge).nfkc().collect();
    unicode::case_fold(&t)
}

/// 一段資訊區塊：（曲名行, 製作資訊樣式行）——照 `seq` 的順序，先連續的製作資訊樣式行、再緊接的一行曲名
/// （`seq` 是從最後一行往回時）；或先曲名再製作資訊（從第一行起時）。沒有製作資訊樣式行時是空的。
/// `near`：兩行是不是接著出現的；沒有標籤的行（歌詞也可能長這樣）離旁邊的製作資訊太久就不收。
fn block(
    seq: &[usize],
    texts: &[String],
    title: Option<&str>,
    forward: bool,
    near: impl Fn(usize, usize) -> bool,
) -> Vec<usize> {
    let is_title = |i: usize| {
        title.is_some_and(|t| title_key(&texts[i]) == t) && look(&texts[i]) != Some(Look::Labelled)
    };
    let mut out = Vec::new();
    let mut k = 0usize;
    if forward && seq.first().is_some_and(|&i| is_title(i)) {
        out.push(seq[0]);
        k = 1;
    }
    // 沒有標籤在前面的，旁邊要有別的製作資訊才算：「甲作曲」夾在有標籤的中間，或整段兩行以上都是
    let mut credits: Vec<usize> = Vec::new();
    let (mut labelled, mut loose, mut last) = (false, true, 0usize);
    let mut before: Option<Look> = None;
    for &i in &seq[k..] {
        let Some(l) = look(&texts[i]) else { break };
        let sure = l == Look::Labelled && before.is_none_or(|b| b == Look::Labelled);
        if !sure && credits.last().is_some_and(|&p| !near(p, i)) {
            break;
        }
        before = Some(l);
        credits.push(i);
        labelled |= l == Look::Labelled;
        loose &= l == Look::Loose;
        if l != Look::Loose {
            last = credits.len();
        }
    }
    if labelled {
        credits.truncate(last);
    } else if !loose || credits.len() < 2 {
        credits.clear();
    }
    if credits.is_empty() {
        return Vec::new();
    }
    let after = k + credits.len();
    out.extend(credits);
    if !forward && seq.get(after).is_some_and(|&i| is_title(i)) {
        out.push(seq[after]);
    }
    out
}

/// 曲名行：和檔頭的標題相同，或整行用引號、書名號包著（後面可以接「feat. 甲」「（…）」這類）。「『窓』 (EDテーマ)」的引號裡是
/// 作品，不是曲名；括號裡另外寫了作品的（「「曲名」(アニメ『窓』主題歌)」）還是曲名。
fn is_title_line(text: &str, title: Option<&str>) -> bool {
    if title.is_some_and(|t| title_key(text) == t) {
        return true;
    }
    let t = text.trim_matches(unicode::is_white_space);
    let Some(close) = t.chars().next().and_then(|c| {
        [
            ('「', '」'),
            ('『', '』'),
            ('《', '》'),
            ('〈', '〉'),
            ('“', '”'),
        ]
        .into_iter()
        .find(|q| q.0 == c)
        .map(|q| q.1)
    }) else {
        return false;
    };
    let Some(at) = t.find(close) else {
        return false;
    };
    let rest = t[at + close.len_utf8()..]
        .trim_start_matches(unicode::is_white_space)
        .to_lowercase();
    let work = !rest.contains(['「', '『', '《', '〈', '“']) && credits::is_work_sentence(t);
    !work
        && (rest.is_empty()
            || ["feat", "ft.", "(", "（", "[", "【", "-", "－", "〜", "～"]
                .iter()
                .any(|p| rest.starts_with(p)))
}

/// 曲名、演唱者、製作資訊之間最多隔多久（PV-582）。
const TITLE_GAP_MS: i64 = 15_000;

/// 歌詞中間的資訊區塊（PV-582）：前奏唱過幾句之後才列製作資訊的歌很多。連續的製作資訊行裡有兩行以上不同的、有標籤的，
/// 或前面緊接著曲名行（中間可以隔一行沒有標籤的演唱者）時，整段連同那兩行都是。
fn inner(
    seq: &[usize],
    texts: &[String],
    title: Option<&str>,
    artists: &[String],
    near: impl Fn(usize, usize) -> bool,
) -> Vec<usize> {
    // 曲名、演唱者與製作資訊是接著出現的：隔太久的是另一句歌詞
    let near = |a: usize, b: usize| near(seq[a], seq[b]);
    let looks: Vec<Option<Look>> = seq.iter().map(|&i| look(&texts[i])).collect();
    let text = |k: usize| texts[seq[k]].as_str();
    let titled = |k: usize| looks[k] != Some(Look::Labelled) && is_title_line(text(k), title);
    let mut out = Vec::new();
    let mut a = 0;
    while a < seq.len() {
        if looks[a] != Some(Look::Labelled) {
            a += 1;
            continue;
        }
        let mut next = a;
        let mut end = a;
        // 兩行都有標籤的，隔多久都是同一段；其中一行沒有標籤的才看隔多久（和開頭、結尾的區塊同一個規則）
        let sure = |k: usize| looks[k] == Some(Look::Labelled);
        while next < seq.len()
            && looks[next].is_some()
            && (next == a || sure(next - 1) && sure(next) || near(next - 1, next))
        {
            next += 1;
            if looks[next - 1] != Some(Look::Loose) {
                end = next;
            }
        }
        // 同一句寫兩次的（對照檔）只算一次
        let labelled: std::collections::BTreeSet<String> = (a..end)
            .filter(|&k| looks[k] == Some(Look::Labelled))
            .map(|k| title_key(text(k)))
            .collect();
        let mut from = a;
        while from > 0
            && matches!(looks[from - 1], Some(Look::Support | Look::Loose))
            && !titled(from - 1)
            && near(from - 1, from)
        {
            from -= 1;
        }
        let head = if from >= 1 && titled(from - 1) && near(from - 1, from) {
            Some(from - 1)
        } else if from >= 2
            && looks[from - 1].is_none()
            && text(from - 1).chars().count() <= 40
            && near(from - 1, from)
            && titled(from - 2)
            && near(from - 2, from - 1)
        {
            Some(from - 2)
        } else {
            None
        };
        // 緊接著曲名的前一行和檔頭的演唱者相同：演唱者寫在曲名前面（「甲」「合成の窓」「作詞：…」）
        let head = match head {
            Some(h) if h > 0 && artists.contains(&name_key(text(h - 1))) && near(h - 1, h) => {
                Some(h - 1)
            }
            h => h,
        };
        if labelled.len() >= 2 || head.is_some() {
            out.extend(&seq[head.unwrap_or(from)..end]);
        }
        a = next.max(a + 1);
    }
    out
}

/// 資訊行、結尾標記、資訊區塊（authoring-conventions §6.1 第 2 步）：只加標記、只填空的結構化欄位。
pub(crate) fn recognize(doc: &mut Document, out: &mut Outcome, end_words: Option<&[String]>) {
    let Some(mi) = doc.tracks.iter().position(|t| t.role == TrackRole::Main) else {
        return;
    };
    let lines = &doc.tracks[mi].lines;
    let texts: Vec<String> = lines.iter().map(line_text).collect();
    // 有字的歌詞行（沒有字的行與原樣行略過，不打斷）
    let seq: Vec<usize> = (0..lines.len())
        .filter(|&i| {
            lines[i].kind == LineKind::Lyric
                && !texts[i].trim_matches(unicode::is_white_space).is_empty()
        })
        .collect();
    let title = doc.meta.title.as_deref().map(title_key);
    // 對照檔（同一個時間好幾行）只看每一組的第一行：假名行與翻譯行照自動分軌的規則跟著它（authoring-conventions §6.6）
    let mut first: Vec<usize> = Vec::new();
    // 每一行屬於哪一組（那一組的第一行）
    let mut group = vec![0usize; lines.len()];
    for &i in &seq {
        let same = first.last().is_some_and(|&p: &usize| {
            line_start(&lines[p]).is_some() && line_start(&lines[p]) == line_start(&lines[i])
        });
        if !same {
            first.push(i);
        }
        group[i] = first.last().copied().unwrap_or(i);
    }
    let rev: Vec<usize> = first.iter().rev().copied().collect();
    // 兩行是不是接著出現的（沒有時間的照順序算）
    let near = |a: usize, b: usize| {
        let at = |i: usize| line_start(&lines[i]).map(|s| i64::from(s.get()));
        match (at(a), at(b)) {
            (Some(a), Some(b)) => (b - a).abs() <= TITLE_GAP_MS,
            _ => true,
        }
    };
    let mut info: Vec<usize> = block(&first, &texts, title.as_deref(), true, near);
    let artists: Vec<String> = doc.meta.artists.iter().map(|a| name_key(a)).collect();
    info.extend(inner(&first, &texts, title.as_deref(), &artists, near));
    info.extend(block(&rev, &texts, title.as_deref(), false, near));
    info.sort_unstable();
    info.dedup();
    // 曲名與製作資訊：只填空的（metadata-and-info-block §2）。曲名優先用引號包著、或和檔頭標題相同的那一行：
    // 曲名剛好是「主題歌」這種用字時，看起來像製作資訊，不能改拿下一行的演唱者
    if doc.meta.title_display.is_none()
        && let Some(&i) = info
            .iter()
            .find(|&&i| is_title_line(&texts[i], title.as_deref()))
    {
        doc.meta.title_display = Some(texts[i].trim_matches(unicode::is_white_space).to_string());
        out.items.push(Item::TitleDisplay { line: lines[i].id });
    }
    for &i in &info {
        let id = lines[i].id;
        let found = credits_of(&texts[i]);
        for (heads, value) in &found {
            for (head, role) in heads.clone() {
                let label = matches!(role, CreditRole::Source | CreditRole::Other)
                    .then_some(head)
                    .filter(|h| !h.is_empty());
                let have = doc
                    .meta
                    .credits
                    .iter()
                    .any(|c| c.role == role && (label.is_none() || c.label == label));
                if !have {
                    doc.meta.credits.push(Credit {
                        role,
                        label,
                        value: value.clone(),
                    });
                    out.items.push(Item::CreditAdded { line: id, role });
                }
            }
        }
        // 寫在曲名前面的演唱者那一行不是曲名（和曲名同名時照樣是）
        let singer = artists.contains(&name_key(&texts[i]))
            && title.as_deref() != Some(title_key(&texts[i]).as_str());
        if look(&texts[i]).is_none() && !singer && doc.meta.title_display.is_none() {
            doc.meta.title_display =
                Some(texts[i].trim_matches(unicode::is_white_space).to_string());
            out.items.push(Item::TitleDisplay { line: id });
        }
    }
    let lines = &mut doc.tracks[mi].lines;
    for &i in &info {
        if !lines[i].marks.info {
            lines[i].marks.info = true;
            out.items.push(Item::InfoLine { line: lines[i].id });
        }
    }
    // 結尾標記：最後一個有字、不是資訊行的歌詞行（資訊行底下的假名行、翻譯行也不算）
    if let Some(&i) = seq
        .iter()
        .rev()
        .find(|&&i| !lines[i].marks.info && !lines[group[i]].marks.info)
    {
        let key = end_key(&texts[i]);
        let hit = match end_words {
            Some(words) => words.iter().any(|w| end_key(w) == key),
            None => END_WORDS.iter().any(|w| end_key(w) == key),
        };
        if !key.is_empty() && hit && !lines[i].marks.end {
            lines[i].marks.end = true;
            out.items.push(Item::EndMark { line: lines[i].id });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{HEADS, end_key, fold, is_credit, name_key, parse_credit, title_key};
    use crate::ir::CreditRole;

    #[test]
    fn credits() {
        assert!(is_credit("作詞：A"));
        assert!(is_credit("作詞者 : A"));
        assert!(is_credit(" 編曲：A・B "));
        assert!(is_credit("Lyrics & Music & Vocal: A"));
        assert!(is_credit("ＶＯＣＡＬ：A"));
        assert!(is_credit("vocal:A"));
        assert!(!is_credit("作詞："));
        assert!(!is_credit("作詞 A"));
        assert!(!is_credit("作詞家：A"));
        assert!(!is_credit("Lyrics & : A"));
        assert!(!is_credit("A：作詞"));
        assert!(is_credit("主題歌：A"));
        assert!(is_credit("ＣＭソング：A"));
        assert!(!is_credit("OP：A"));
        assert!(is_credit("歌手：A"));
        assert!(is_credit("演唱：A・B"));
        assert!(!is_credit("歌手"));
        assert!(is_credit("翻譯：A"));
        assert!(is_credit("訳:A"));
        // 好幾個標籤頭用・／/、接起來（PV-96）
        let (heads, v) = parse_credit("作詞・作曲・編曲者：Sample’s Band").expect("認得");
        assert_eq!(
            heads.iter().map(|h| h.1).collect::<Vec<_>>(),
            vec![CreditRole::Lyrics, CreditRole::Music, CreditRole::Arrange]
        );
        assert_eq!(v, "Sample’s Band");
        assert!(is_credit("作詞／作曲：A"));
        assert!(is_credit("作詞、作曲：A"));
        // 接起來的後面還是要是標籤頭
        assert!(!is_credit("作詞・愛してる：A"));
    }

    #[test]
    fn parsed() {
        let (heads, value) = parse_credit("Lyrics & Music：A B").expect("樣式");
        assert_eq!(value, "A B");
        assert_eq!(
            heads,
            vec![
                ("Lyrics".to_string(), CreditRole::Lyrics),
                ("Music".to_string(), CreditRole::Music)
            ]
        );
        let (heads, _) = parse_credit("翻譯：A").expect("樣式");
        assert_eq!(heads, vec![("翻譯".to_string(), CreditRole::Other)]);
    }

    /// 資訊區塊認各地的用字：歌詞裡也會出現的標籤、沒有標籤在前面的，要有別的製作資訊陪著。
    #[test]
    fn info_blocks_know_regional_labels() {
        use super::block;
        let head = |lines: &[&str]| {
            let texts: Vec<String> = lines.iter().map(|s| (*s).to_string()).collect();
            let seq: Vec<usize> = (0..texts.len()).collect();
            block(&seq, &texts, None, true, |_, _| true)
        };
        assert_eq!(
            head(&["填詞：甲", "작곡: 乙", "Arranged by Lee", "歌詞"]),
            [0, 1, 2]
        );
        assert_eq!(
            head(&["作詞：甲", "Chorus: 乙", "Guitar: 丙", "歌詞"]),
            [0, 1, 2]
        );
        assert!(head(&["Chorus: ラララ", "Guitar: ジャン", "歌詞"]).is_empty());
        assert_eq!(head(&["甲作詞", "乙作曲", "歌詞"]), [0, 1]);
        assert!(head(&["君と作曲", "歌詞"]).is_empty());
        assert_eq!(
            head(&["作詞：甲", "乙作曲", "編曲：丙", "君と作曲"]),
            [0, 1, 2]
        );
        assert_eq!(head(&["作詞：甲", "ドラマ『窓』主題歌", "歌詞"]), [0, 1]);
        assert!(head(&["ドラマ『窓』主題歌", "歌詞"]).is_empty());
    }

    /// 歌詞中間的資訊區塊（PV-582）：兩行以上有標籤的，或前面有曲名行；曲名行與演唱者那一行也算。
    #[test]
    fn info_blocks_in_the_middle_of_the_song() {
        use super::inner;
        let find = |lines: &[&str], title: Option<&str>| {
            let texts: Vec<String> = lines.iter().map(|s| (*s).to_string()).collect();
            let seq: Vec<usize> = (0..texts.len()).collect();
            // 每一行隔 4 秒
            let artists = [name_key("春風リコ")];
            inner(
                &seq,
                &texts,
                title.map(title_key).as_deref(),
                &artists,
                |a, b| a.abs_diff(b) * 4_000 <= 15_000,
            )
        };
        let song = [
            "朝の光が",
            "差している",
            "「合成の窓」",
            "春風リコ",
            "作詞：甲",
            "作曲：乙",
            "アニメ「窓」OPテーマ",
            "夜の月が",
        ];
        assert_eq!(find(&song, None), [2, 3, 4, 5, 6]);
        assert_eq!(find(&["一", "作詞：甲", "作曲：乙", "二"], None), [1, 2]);
        assert_eq!(
            find(&["一", "合成の窓", "歌手：甲", "二"], Some("合成の窓")),
            [1, 2]
        );
        assert_eq!(
            find(&["一", "「合成の窓」 feat.甲", "歌手：乙", "二"], None),
            [1, 2]
        );
        assert_eq!(
            find(&["春風リコ", "「合成の窓」", "作詞：甲", "一"], None),
            [0, 1, 2],
            "演唱者寫在曲名前面（和檔頭的相同）"
        );
        assert_eq!(find(&["一", "「合成の窓」", "作詞：甲"], None), [1, 2]);
        // 只有一行、前面不是曲名：不算
        assert!(find(&["一", "歌：甲", "二"], None).is_empty());
        assert!(find(&["一", "「窓」という名の店", "歌：甲", "二"], None).is_empty());
        assert!(
            find(&["一", "歌：甲", "歌：甲", "二"], None).is_empty(),
            "同一句兩次只算一次"
        );
        assert!(find(&["Chorus: 一", "Guitar: 二"], None).is_empty());
        // 曲名之後隔很久才列製作資訊：中間那句是歌詞
        let texts: Vec<String> = ["「合成の窓」", "ラララ", "作詞：甲", "作曲：乙"]
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        let at = [0i64, 9_000, 33_000, 35_000];
        assert_eq!(
            inner(&[0, 1, 2, 3], &texts, None, &[], |a, b| {
                (at[a] - at[b]).abs() <= super::TITLE_GAP_MS
            }),
            [2, 3]
        );
    }

    /// 讀一份歌詞、只跑資訊區塊：（每一行是不是資訊行, 顯示的曲名, 製作資訊的值）。
    fn song(src: &str) -> (Vec<bool>, Option<String>, Vec<String>) {
        use crate::formats::FormatId;
        use crate::formats::lrc_read::read;
        use crate::formats::read::ReadOptions;
        let mut r =
            read(src.as_bytes(), FormatId::Simple, &ReadOptions::default()).expect("讀得出");
        super::recognize(&mut r.document, &mut super::Outcome::default(), None);
        let d = r.document;
        (
            d.tracks[0].lines.iter().map(|l| l.marks.info).collect(),
            d.meta.title_display.clone(),
            d.meta.credits.iter().map(|c| c.value.clone()).collect(),
        )
    }

    /// 沒有標籤的那一句離製作資訊太久：是歌詞，不收進資訊區塊。
    #[test]
    fn a_line_far_from_the_credits_is_a_lyric() {
        let (info, _, credits) = song(
            "[00:05.00]一\n[00:10.00]君と作曲\n[00:50.00]作詞：甲\n[00:52.00]作曲：乙\n[00:55.00]二\n",
        );
        assert_eq!(info, [false, false, true, true, false]);
        assert_eq!(credits, ["甲", "乙"]);
        // 兩行都有標籤：隔得久也是製作資訊
        let (info, ..) =
            song("[00:05.00]一\n[00:10.00]作詞：甲\n[00:30.00]作曲：乙\n[00:35.00]二\n");
        assert_eq!(info, [false, true, true, false]);
        // 接著出現的照樣收
        let (info, ..) =
            song("[00:05.00]一\n[00:48.00]丙作曲\n[00:50.00]作詞：甲\n[00:52.00]編曲：乙\n");
        assert_eq!(info, [false, true, true, true]);
    }

    /// 一行寫了好幾組：每一組各一筆；標籤合寫的（作詞・作曲）還是一組。
    #[test]
    fn one_line_with_several_credits() {
        for l in [
            "作詞：甲 / 作曲：乙",
            "作詞：甲　作曲：乙",
            "作詞：甲、作曲：乙",
            "作詞：甲, 作曲：乙",
        ] {
            let got = super::credits_of(l);
            let roles: Vec<_> = got.iter().map(|(h, v)| (h[0].1, v.as_str())).collect();
            assert_eq!(
                roles,
                [(CreditRole::Lyrics, "甲"), (CreditRole::Music, "乙")],
                "{l}"
            );
        }
        let got = super::credits_of("作詞：甲、丙 / 訳：乙 / CMソング：丁");
        let roles: Vec<_> = got.iter().map(|(h, v)| (h[0].1, v.as_str())).collect();
        assert_eq!(
            roles,
            [
                (CreditRole::Lyrics, "甲、丙"),
                (CreditRole::Other, "乙"),
                (CreditRole::Source, "丁")
            ]
        );
        let got = super::credits_of("作詞・作曲：甲");
        assert_eq!((got.len(), got[0].0.len(), got[0].1.as_str()), (1, 2, "甲"));
    }

    /// 曲名剛好以 ed、op、ost 結尾：不是作品的整句；演唱者寫在曲名前面時，曲名照樣是曲名那一行。
    #[test]
    fn titles_are_not_works_or_singers() {
        for title in ["「Red」", "「Lost」", "「Stop」"] {
            let (info, shown, credits) = song(&format!(
                "[00:01.00]{title}\n[00:03.00]作詞：甲\n[00:05.00]作曲：乙\n[00:09.00]一\n"
            ));
            assert_eq!(info, [true, true, true, false], "{title}");
            assert_eq!(shown.as_deref(), Some(title));
            assert_eq!(credits, ["甲", "乙"], "{title}");
        }
        let (_, shown, credits) = song(
            "[00:01.00]「主題歌」\n[00:03.00]春風リコ\n[00:05.00]作詞：甲\n[00:07.00]作曲：乙\n[00:09.00]一\n",
        );
        assert_eq!(shown.as_deref(), Some("「主題歌」"), "不是下一行的演唱者");
        assert_eq!(credits, ["甲", "乙"], "曲名不多一筆出處");
        let rest = "[00:05.00]作詞：甲\n[00:07.00]作曲：乙\n[00:09.00]一\n";
        let (_, shown, credits) = song(&format!("[00:01.00]『窓辺の物語』 (EDテーマ)\n{rest}"));
        assert_eq!(shown, None, "引號裡是作品");
        assert_eq!(credits, ["『窓辺の物語』 (EDテーマ)", "甲", "乙"]);
        let quoted = "「アニメ『窓辺の物語』主題歌」";
        let (_, shown, credits) = song(&format!("[00:01.00]{quoted}\n{rest}"));
        assert_eq!((shown, credits[0].as_str()), (None, quoted));
        let with_work = "「合成の窓」(アニメ『窓辺の物語』主題歌)";
        let (_, shown, _) = song(&format!("[00:01.00]{with_work}\n{rest}"));
        assert_eq!(shown.as_deref(), Some(with_work));
        let (info, shown, _) = song(
            "[ar:春風リコ]\n[00:01.00]春風リコ\n[00:03.00]「合成の窓」\n[00:05.00]作詞：甲\n[00:09.00]一\n",
        );
        assert_eq!(info, [true, true, true, false]);
        assert_eq!(shown.as_deref(), Some("「合成の窓」"));
    }

    #[test]
    fn keys() {
        assert_eq!(title_key(" 「Ａbc」 "), "abc");
        assert_eq!(end_key("～終わり～"), "終わり");
        assert_eq!(end_key("- END -"), "end");
        assert_eq!(end_key("（完）"), "完");
        assert_eq!(end_key("The End"), "the end");
    }

    /// 照順序試：一個標籤頭是另一個的開頭時，長的要排在前面（例：歌手、歌）。
    #[test]
    fn longer_heads_first() {
        for (i, (short, _)) in HEADS.iter().enumerate() {
            for (long, _) in &HEADS[i + 1..] {
                assert!(!long.starts_with(short), "{long} must precede {short}");
            }
        }
        for (h, _) in HEADS {
            assert_eq!(fold(h), *h, "heads are stored folded");
        }
    }
}
