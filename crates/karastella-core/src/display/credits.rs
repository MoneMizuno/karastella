//! 製作資訊名牌：一行製作資訊拆成名牌——種類（決定圖示）、標籤字（照原文）、人名（含附註、聲優）。
//! 只是顯示用的分類：不改 IR、不改歌詞檔（存檔照現有的資訊區塊辨識）。
//!
//! 規則：
//! - 標籤＋冒號（全形或半形，前後空白不限）；單字標籤（詞、曲、編、監）一定要接冒號。
//! - 一行有好幾個角色時，先找出所有「已知標籤＋冒號」的位置再切段（不先用「/」切）。
//! - 合併標籤（作詞・作曲、作詞作曲、詞曲、Words & Music、Written by）拆成作詞與作曲兩種、同一組人名。
//! - 「by」的寫法（Lyrics by 甲）。
//! - 沒有標籤在前面的（「甲作曲」、作品的整句）只在資訊區塊裡認（[`parse_loose`]）。
//! - 人名：「、」「，」「,」與前後有空白的「／」「/」切成多位；「・」「&」「×」不切；附註括號分聲優、聲部、所屬。

/// 名牌的種類（決定圖示）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreditKind {
    Vocal,
    Feat,
    Cast,
    Lyrics,
    Music,
    Arrange,
    Produce,
    Chorus,
    Mix,
    Perform,
    Translate,
    Title,
    Album,
    Source,
    Copyright,
    Other,
}

impl CreditKind {
    /// 圖示的代號（畫面照這個選 SVG）。
    #[must_use]
    pub fn icon(self) -> &'static str {
        match self {
            CreditKind::Vocal => "mic",
            CreditKind::Feat => "people",
            CreditKind::Cast => "mask",
            CreditKind::Lyrics => "pen",
            CreditKind::Music => "note",
            CreditKind::Arrange => "sliders",
            CreditKind::Produce => "star",
            CreditKind::Chorus => "mic",
            CreditKind::Mix => "phones",
            CreditKind::Perform => "note",
            CreditKind::Translate => "globe",
            CreditKind::Title => "sleeve",
            CreditKind::Album => "disc",
            CreditKind::Source => "tv",
            CreditKind::Copyright => "copy",
            CreditKind::Other => "info",
        }
    }

    /// 作品類（曲名、專輯、出處、版權）：內容整句照原文，不拆人名。
    #[must_use]
    pub fn is_work(self) -> bool {
        matches!(
            self,
            CreditKind::Title | CreditKind::Album | CreditKind::Source | CreditKind::Copyright
        )
    }
}

/// 名牌上的一位。
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct CreditName {
    pub name: String,
    /// 附註（聲部、所屬）：小字接在人名下；沒有時空字串
    pub note: String,
    /// 聲優（角色名(CV:聲優)）；沒有時空字串
    pub cv: String,
}

/// 一張名牌：種類、標籤字（照原文）、人名（作品類只有一筆、整句照原文）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreditPart {
    pub kind: CreditKind,
    pub label: String,
    pub names: Vec<CreditName>,
    /// 標籤後面的內容（整段照原文）；連起來的標籤每一張都一樣
    pub text: String,
}

use CreditKind as K;

/// 標籤用字（各地的寫法，只收有出處的；長的排前面比，拉丁字母不分大小寫）。
/// 第三欄：只有一個字、一定要接冒號才算。
const LABELS: &[(&str, CreditKind)] = &[
    // 合併標籤先比（拆成作詞＋作曲）
    ("作詞・作曲", K::Lyrics),
    ("作詞作曲", K::Lyrics),
    ("作词作曲", K::Lyrics),
    ("詞曲", K::Lyrics),
    ("词曲", K::Lyrics),
    ("words & music", K::Lyrics),
    ("lyrics & music", K::Lyrics),
    ("written by", K::Lyrics),
    // 帶英文別名的（整串一個標籤）
    ("作詞/lyricist", K::Lyrics),
    ("作曲/composer", K::Music),
    ("編曲/arranger", K::Arrange),
    ("作词 lyrics", K::Lyrics),
    ("作曲 composer", K::Music),
    ("编曲 arranger", K::Arrange),
    // 演唱
    ("lead vocals", K::Vocal),
    ("performed by", K::Vocal),
    ("ボーカル", K::Vocal),
    ("アーティスト", K::Vocal),
    ("artist", K::Vocal),
    ("singer", K::Vocal),
    ("歌唱", K::Vocal),
    ("かしゅ", K::Vocal),
    ("うた", K::Vocal),
    ("vocals", K::Vocal),
    ("vocal", K::Vocal),
    ("vo.", K::Vocal),
    ("演出者", K::Vocal),
    ("演唱者", K::Vocal),
    ("歌手", K::Vocal),
    ("演唱", K::Vocal),
    ("主唱", K::Vocal),
    ("가수", K::Vocal),
    ("노래", K::Vocal),
    ("歌", K::Vocal),
    ("唄", K::Vocal),
    // 合作
    ("featuring", K::Feat),
    ("feat.", K::Feat),
    ("ft.", K::Feat),
    // 角色與聲優
    ("cv.", K::Cast),
    ("cv", K::Cast),
    // 作詞
    ("lyrics by", K::Lyrics),
    ("words by", K::Lyrics),
    ("lyricist", K::Lyrics),
    ("作詞者", K::Lyrics),
    ("作詩", K::Lyrics),
    ("さくししゃ", K::Lyrics),
    ("さくし", K::Lyrics),
    ("補作詞", K::Lyrics),
    ("作詞", K::Lyrics),
    ("作词", K::Lyrics),
    ("填詞", K::Lyrics),
    ("填词", K::Lyrics),
    ("작사", K::Lyrics),
    ("lyrics", K::Lyrics),
    ("詞", K::Lyrics),
    ("词", K::Lyrics),
    // 作曲
    ("composed by", K::Music),
    ("music by", K::Music),
    ("composer", K::Music),
    ("作曲者", K::Music),
    ("さっきょくしゃ", K::Music),
    ("さっきょく", K::Music),
    ("作曲", K::Music),
    ("작곡", K::Music),
    ("music", K::Music),
    ("曲", K::Music),
    // 編曲
    ("arranged by", K::Arrange),
    ("arranger", K::Arrange),
    ("arrangement", K::Arrange),
    ("arrange", K::Arrange),
    ("へんきょくしゃ", K::Arrange),
    ("へんきょく", K::Arrange),
    ("編曲者", K::Arrange),
    ("編曲", K::Arrange),
    ("编曲", K::Arrange),
    ("편곡", K::Arrange),
    ("編", K::Arrange),
    // 製作
    ("produced by", K::Produce),
    ("producer", K::Produce),
    ("プロデュース", K::Produce),
    ("製作人", K::Produce),
    ("制作人", K::Produce),
    ("監製", K::Produce),
    ("监制", K::Produce),
    ("監", K::Produce),
    // 和聲
    ("background vocals", K::Chorus),
    ("コーラス", K::Chorus),
    ("chorus", K::Chorus),
    ("cho.", K::Chorus),
    ("和音", K::Chorus),
    ("和聲", K::Chorus),
    ("和声", K::Chorus),
    // 混音與母帶
    ("mixed by", K::Mix),
    ("mastered by", K::Mix),
    ("mixing", K::Mix),
    ("mastering", K::Mix),
    ("mix", K::Mix),
    ("ミックス", K::Mix),
    ("マスタリング", K::Mix),
    ("混音", K::Mix),
    ("母帶", K::Mix),
    ("母带", K::Mix),
    ("믹싱", K::Mix),
    ("마스터링", K::Mix),
    // 演奏
    ("guitar", K::Perform),
    ("bass", K::Perform),
    ("drums", K::Perform),
    ("piano", K::Perform),
    ("keyboard", K::Perform),
    ("吉他", K::Perform),
    ("貝斯", K::Perform),
    ("鼓", K::Perform),
    ("鋼琴", K::Perform),
    ("ギター", K::Perform),
    ("ベース", K::Perform),
    ("ドラム", K::Perform),
    // 翻譯
    ("訳詞", K::Translate),
    ("訳", K::Translate),
    ("譯", K::Translate),
    ("译", K::Translate),
    ("中国語歌詞翻訳", K::Translate),
    ("中国語翻訳", K::Translate),
    ("中国語訳", K::Translate),
    ("日本語訳", K::Translate),
    ("英語訳", K::Translate),
    ("歌詞翻訳", K::Translate),
    ("翻訳者", K::Translate),
    ("翻訳", K::Translate),
    ("対訳", K::Translate),
    ("ほんやく", K::Translate),
    ("歌詞翻譯", K::Translate),
    ("歌词翻译", K::Translate),
    ("中文翻譯", K::Translate),
    ("中文翻译", K::Translate),
    ("translated by", K::Translate),
    ("translation", K::Translate),
    ("translator", K::Translate),
    ("번역", K::Translate),
    ("翻譯", K::Translate),
    ("翻译", K::Translate),
    ("譯", K::Translate),
    // 作品
    ("曲名", K::Title),
    ("タイトル", K::Title),
    ("歌名", K::Title),
    ("title", K::Title),
    ("專輯", K::Album),
    ("专辑", K::Album),
    ("アルバム", K::Album),
    ("収録アルバム", K::Album),
    ("收錄專輯", K::Album),
    ("收录专辑", K::Album),
    ("シングル", K::Album),
    ("앨범", K::Album),
    ("album", K::Album),
    ("主題曲", K::Source),
    ("主題歌", K::Source),
    ("cmソング", K::Source),
    ("イメージソング", K::Source),
    ("タイアップ", K::Source),
    ("插曲", K::Source),
    ("挿入歌", K::Source),
    ("タイアップ", K::Source),
    ("原曲", K::Source),
    ("出品", K::Copyright),
    ("レーベル", K::Copyright),
    ("label", K::Copyright),
    // 沒有專屬種類的
    ("サークル", K::Other),
    ("イラスト", K::Other),
    ("illustration", K::Other),
    ("illust", K::Other),
    ("動画", K::Other),
    ("animation", K::Other),
    ("movie", K::Other),
    ("調声", K::Other),
    ("調教", K::Other),
    ("op", K::Copyright),
    ("sp", K::Copyright),
];

/// 單字標籤：一定要接冒號（歌詞本身可能以這些字開頭）。
fn single(label: &str) -> bool {
    label.chars().count() == 1
}

fn is_colon(c: char) -> bool {
    crate::chars::PREFIX_COLONS.contains(&c)
}

/// 「by」形的標籤（後面接空白就算，不必冒號）。
fn by_form(label: &str) -> bool {
    label.ends_with(" by")
}

/// 比對標籤用的寫法：全形的英數字、半形的假名當一般寬度，拉丁字母不分大小寫。
fn plain(c: char) -> char {
    let c = crate::unicode::width_fold(c);
    let mut low = c.to_lowercase();
    match (low.next(), low.next()) {
        (Some(x), None) => x,
        _ => c,
    }
}

/// 逐字照 [`plain`]，連同原文的位元組數；半形假名後面的濁點、半濁點合成一個字（「ﾎﾞ」是「ボ」）。
fn plain_chars(s: &str) -> impl Iterator<Item = (char, usize)> + '_ {
    let mut chars = s.chars().peekable();
    std::iter::from_fn(move || {
        let raw = chars.next()?;
        let (mut c, mut len) = (plain(raw), raw.len_utf8());
        if let Some(&next) = chars.peek()
            && let mark @ ('\u{3099}' | '\u{309a}') = plain(next)
            && let Some(one) = unicode_normalization::char::compose(c, mark)
        {
            (c, len) = (one, len + next.len_utf8());
            chars.next();
        }
        Some((c, len))
    })
}

fn plain_text(s: &str) -> String {
    plain_chars(s).map(|x| x.0).collect()
}

/// `rest` 的開頭是不是 `label`（照 [`plain_chars`] 比）：是的話回原文用了幾個位元組。
fn label_len(rest: &str, label: &str) -> Option<usize> {
    let mut chars = plain_chars(rest);
    let mut len = 0;
    for want in label.chars() {
        len += chars.next().filter(|x| x.0 == want)?.1;
    }
    Some(len)
}

/// 在 `rest` 開頭找最長的已知標籤（不看後面接什麼）：回 (長度, 種類)。拉丁字母的標籤後面不能直接接字母（「Mixing」不認成「mix」）。
/// 每個可能的起點都要比一次，所以只看標籤那麼長、不動後面整段：不然很長的行會變成平方級。
fn word_at(rest: &str) -> Option<(usize, CreditKind)> {
    let first = plain_chars(rest).next()?.0;
    let mut best: Option<(usize, CreditKind)> = None;
    for (label, kind) in LABELS {
        let Some(len) = label
            .starts_with(first)
            .then(|| label_len(rest, label))
            .flatten()
        else {
            continue;
        };
        let next = rest[len..].chars().next();
        if label.is_ascii() && next.is_some_and(char::is_alphanumeric) {
            continue;
        }
        if best.is_none_or(|(l, _)| len > l) {
            best = Some((len, *kind));
        }
    }
    best
}

/// 連接標籤的符號（「作曲・編曲」「詞/曲」「Words & Music」）。
fn joiner(rest: &str) -> usize {
    for j in [" & ", "・", "·", "／", "/", "＆", "&", "、"] {
        if rest.starts_with(j) {
            return j.len();
        }
    }
    0
}

/// 在 `s` 的位置 `at` 開頭找標籤（可以是用「・」「/」「&」連起來的好幾個）：回 (標籤原文的長度, 種類, 內容的起點)。
/// 後面要接冒號（全形或半形，前後空白不限）；「by」形的接空白就算。單字標籤（詞、曲、編、監）一定要接冒號。
/// 不是的話回看到哪裡為止：連起來的一串後面沒有冒號時，從中間任何一個開始也會走到同一個結尾，不必再試。
fn label_at(s: &str, at: usize) -> Result<(usize, Vec<CreditKind>, usize), usize> {
    let mut pos = at;
    let mut kinds = Vec::new();
    loop {
        let (len, kind) = word_at(&s[pos..]).ok_or(pos)?;
        // 合併標籤本身（「作詞作曲」「Written by」等）展開成好幾種
        for k in expand(&plain_text(&s[pos..pos + len]), kind) {
            if !kinds.contains(&k) {
                kinds.push(k);
            }
        }
        pos += len;
        let j = joiner(&s[pos..]);
        if j > 0 && word_at(&s[pos + j..]).is_some() {
            pos += j;
            continue;
        }
        break;
    }
    let label_end = pos;
    let after = &s[label_end..];
    let trimmed = after.trim_start_matches([' ', '\u{3000}', '\t']);
    let gap = after.len() - trimmed.len();
    let colon = trimmed.chars().next().is_some_and(is_colon);
    let label = plain_text(&s[at..label_end]);
    if colon {
        Ok((
            label_end - at,
            kinds,
            label_end + gap + trimmed.chars().next().map_or(0, char::len_utf8),
        ))
    } else if by_form(&label) && gap > 0 && !single(&label) {
        Ok((label_end - at, kinds, label_end + gap))
    } else {
        Err(label_end)
    }
}

/// 合併標籤展開成作詞＋作曲；其他照原本的一種。
fn expand(label: &str, kind: CreditKind) -> Vec<CreditKind> {
    let l = label.trim();
    if [
        "作詞・作曲",
        "作詞作曲",
        "作词作曲",
        "詞曲",
        "词曲",
        "words & music",
        "lyrics & music",
        "written by",
    ]
    .contains(&l)
    {
        vec![K::Lyrics, K::Music]
    } else {
        vec![kind]
    }
}

/// 人名：切成多位、附註與聲優分開。
#[must_use]
pub fn split_names(text: &str) -> Vec<CreditName> {
    let mut parts: Vec<String> = Vec::new();
    let mut cur = String::new();
    let chars: Vec<char> = text.chars().collect();
    let mut depth = 0i32;
    for (i, &c) in chars.iter().enumerate() {
        match c {
            '(' | '（' | '[' | '［' | '【' => depth += 1,
            ')' | '）' | ']' | '］' | '】' => depth -= 1,
            _ => {}
        }
        let spaced_slash = (c == '/' || c == '／')
            && i > 0
            && chars[i - 1].is_whitespace()
            && chars.get(i + 1).is_some_and(|n| n.is_whitespace());
        // 小字形、半形的頓號與逗號也算
        let comma = matches!(c, '、' | '﹑' | '､' | '，' | '﹐' | ',');
        if depth <= 0 && (comma || spaced_slash) {
            parts.push(std::mem::take(&mut cur));
            continue;
        }
        cur.push(c);
    }
    parts.push(cur);
    parts
        .into_iter()
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .map(|p| one_name(&p))
        .collect()
}

/// 一位：拿出結尾的附註括號（聲優、聲部、所屬）與「@所屬」。
fn one_name(p: &str) -> CreditName {
    let mut name = p.trim().to_string();
    let mut note = String::new();
    let mut cv = String::new();
    // 結尾的括號
    for (open, close) in [
        ('(', ')'),
        ('（', '）'),
        ('［', '］'),
        ('[', ']'),
        ('【', '】'),
    ] {
        if name.ends_with(close)
            && let Some(i) = name.rfind(open)
            && i > 0
        {
            let inner = name[i + open.len_utf8()..name.len() - close.len_utf8()]
                .trim()
                .to_string();
            name = name[..i].trim().to_string();
            match strip_cv(&inner) {
                Some(v) => cv = v,
                None => note = inner,
            }
            break;
        }
    }
    // 「CV.聲優」寫在後面（沒有括號）
    if cv.is_empty()
        && let Some(i) = name.find(" CV.").or_else(|| name.find(" CV:"))
    {
        cv = name[i + 4..].trim().to_string();
        name = name[..i].trim().to_string();
    }
    // 香港式的「人名@公司」
    if note.is_empty()
        && let Some(i) = name.find('@')
        && i > 0
    {
        note = name[i + 1..].trim().to_string();
        name = name[..i].trim().to_string();
    }
    CreditName { name, note, cv }
}

/// 「CV:甲」「CV：甲」「CV.甲」「CV 甲」→ 甲。
fn strip_cv(s: &str) -> Option<String> {
    let t = s.trim();
    let l = t.to_lowercase();
    if !l.starts_with("cv") {
        return None;
    }
    let rest = t[2..]
        .trim_start_matches([':', '：', '.', ' ', '\u{3000}'])
        .trim();
    (!rest.is_empty()).then(|| rest.to_string())
}

/// 沒有標籤、但人名寫了聲優（「角色(CV:聲優)、…」）：整行一張「角色與聲優」的名牌。
fn cast_only(s: &str) -> Option<Vec<CreditPart>> {
    let names = split_names(s);
    names.iter().any(|n| !n.cv.is_empty()).then(|| {
        vec![CreditPart {
            kind: K::Cast,
            label: String::new(),
            names,
            text: s.to_string(),
        }]
    })
}

/// 寫在人名後面的標籤（「甲作曲」；長的排前面比）。
const AFTER_NAMES: &[&str] = &[
    "作詞・作曲",
    "作詞作曲",
    "作词作曲",
    "詞曲",
    "词曲",
    "作詞",
    "作词",
    "填詞",
    "填词",
    "作曲",
    "編曲",
    "编曲",
    "演唱",
    "主唱",
    "監製",
    "监制",
    "混音",
    "翻譯",
    "翻译",
    "작사",
    "작곡",
    "편곡",
    "プロデュース",
];

/// 作品的整句結尾（「作品『X』エンディングテーマ」；括號裡的 OP、ED；後面可以有編號）。
const WORK_ENDS: &[&str] = &[
    "エンディングテーマ",
    "オープニングテーマ",
    "エンディング",
    "オープニング",
    "テーマソング",
    "イメージソング",
    "テーマ曲",
    "opテーマ",
    "edテーマ",
    "主題歌",
    "主題曲",
    "主题曲",
    "挿入歌",
    "插曲",
    "劇中歌",
    "片頭曲",
    "片头曲",
    "片尾曲",
];

/// 同上，拉丁字母的：要是完整的一個字，而且寫在書名號外面（曲名「Red」「Lost」不是作品）。
const WORK_ENDS_LATIN: &[&str] = &["op", "ed", "ost"];

/// 作品的整句開頭（沒有書名號時）。
const WORK_HEADS: &[&str] = &[
    "tvアニメ",
    "テレビアニメ",
    "アニメ",
    "劇場版",
    "映画",
    "ドラマ",
    "ゲーム",
    "pcゲーム",
    "電影",
    "电影",
    "動畫",
    "动画",
    "電視劇",
    "电视剧",
    "드라마",
    "영화",
];

/// 作品的整句：有書名號（或以「アニメ」「映画」這類字開頭），結尾是主題曲這類的字（可以在括號裡、後面可以有編號）。
#[must_use]
pub fn is_work_sentence(text: &str) -> bool {
    const NAMES: [(char, char); 3] = [('『', '』'), ('「', '」'), ('《', '》')];
    let t = plain_text(text.trim());
    // 整行就是一組引號：看裡面。曲名就叫「主題歌」的不是作品，「アニメ『窓』主題歌」整句包起來的照樣是
    let t = NAMES
        .iter()
        .find_map(|&(a, b)| {
            let inner = t.strip_prefix(a)?.strip_suffix(b)?;
            (!inner.contains(b)).then(|| inner.to_string())
        })
        .unwrap_or(t);
    let quoted = NAMES
        .iter()
        .any(|&(a, b)| t.find(a).is_some_and(|i| t[i..].contains(b)));
    // 後面的括號與編號拿掉
    let end = |close: &[char]| {
        t.trim_end_matches(close)
            .trim_end()
            .trim_end_matches(|c: char| c.is_ascii_digit() || c.is_whitespace())
    };
    let latin = end(&[')', '）', ']', '】']);
    (quoted || WORK_HEADS.iter().any(|w| t.starts_with(w)))
        && (WORK_ENDS
            .iter()
            .any(|w| end(&[')', '）', '」', '』', ']', '】']).ends_with(w))
            || WORK_ENDS_LATIN.iter().any(|w| {
                latin
                    .strip_suffix(w)
                    .and_then(|rest| rest.chars().next_back())
                    .is_some_and(|c| !c.is_ascii_alphanumeric())
            }))
}

/// 沒有標籤在前面的製作資訊：人名在前、標籤在後，或作品的整句。歌詞也可能長這樣，
/// 所以只給資訊區塊裡的行用。
#[must_use]
pub fn parse_loose(text: &str) -> Option<Vec<CreditPart>> {
    let s = text.trim();
    if is_work_sentence(s) {
        return Some(vec![CreditPart {
            kind: K::Source,
            label: String::new(),
            names: vec![CreditName {
                name: s.to_string(),
                ..CreditName::default()
            }],
            text: s.to_string(),
        }]);
    }
    let label = AFTER_NAMES.iter().find(|l| s.ends_with(*l))?;
    let who = s[..s.len() - label.len()].trim_end();
    let names = split_names(who);
    if names.is_empty() || !names.iter().all(|n| crate::chars::looks_like_name(&n.name)) {
        return None;
    }
    let (_, kind) = word_at(label)?;
    Some(
        expand(label, kind)
            .into_iter()
            .enumerate()
            .map(|(k, kind)| CreditPart {
                kind,
                label: if k == 0 {
                    (*label).to_string()
                } else {
                    String::new()
                },
                names: names.clone(),
                text: who.to_string(),
            })
            .collect(),
    )
}

/// 一行寫好幾組時，組和組之間的符號。
const BETWEEN: [char; 10] = ['/', '／', '|', '｜', '、', '，', ',', '；', ';', '・'];

/// 引號、書名號、括號：裡面的標籤是內容（「曲名：『甲、作曲：乙』」），不從那裡切。
const QUOTES: [(char, char); 8] = [
    ('「', '」'),
    ('『', '』'),
    ('《', '》'),
    ('〈', '〉'),
    ('“', '”'),
    ('（', '）'),
    ('(', ')'),
    ('【', '】'),
];

/// 從 `at` 那個 `open` 起，對應的 `close` 後面是哪裡（裡面同一種括號一層一層算）；收不起來時 None。
fn after_close(s: &str, at: usize, (open, close): (char, char)) -> Option<usize> {
    let mut depth = 0usize;
    for (i, c) in s[at..].char_indices() {
        if c == open {
            depth += 1;
        } else if c == close {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(at + i + c.len_utf8());
            }
        }
    }
    None
}

/// 一行製作資訊 → 名牌（認不出任何已知標籤時 None：照一般歌詞顯示）。
#[must_use]
pub fn parse_line(text: &str) -> Option<Vec<CreditPart>> {
    let s = text.trim();
    // 找出所有「已知標籤＋冒號」的位置：行首，或前面是空白（全形半形）、「/」「|」、頓號、逗號、分號（全形半形）
    let mut hits: Vec<(usize, usize, Vec<CreditKind>, usize)> = Vec::new(); // (標籤起點, 標籤長, 種類, 內容起點)
    let mut i = 0;
    // 每一種引號還要不要（一層一層算、找最近的收尾）：收不起來過一次就不再試，不然整行都是「「」時每一個都要找到底
    let mut look = [(true, true); QUOTES.len()];
    while i < s.len() {
        if i > 0
            && let Some(q) = QUOTES.iter().position(|(a, _)| s[i..].starts_with(*a))
        {
            let (nested, any) = &mut look[q];
            let mut end = if *nested {
                after_close(s, i, QUOTES[q])
            } else {
                None
            };
            if end.is_none() && *any {
                *nested = false;
                let close = QUOTES[q].1;
                end = s[i..].find(close).map(|n| i + n + close.len_utf8());
                *any = end.is_some();
            }
            if let Some(end) = end {
                i = end;
                continue;
            }
        }
        let boundary = i == 0 || {
            let prev = s[..i].chars().next_back().unwrap_or(' ');
            prev.is_whitespace() || BETWEEN.contains(&prev)
        };
        if boundary {
            match label_at(s, i) {
                Ok((len, kinds, end)) => {
                    hits.push((i, len, kinds, end));
                    i = end;
                    continue;
                }
                Err(end) if end > i => {
                    i = end;
                    continue;
                }
                Err(_) => {}
            }
        }
        i += s[i..].chars().next().map_or(1, char::len_utf8);
    }
    if hits.first().is_none_or(|h| h.0 != 0) {
        return cast_only(s);
    }
    let mut out = Vec::new();
    for (n, (start, len, kinds, body)) in hits.iter().enumerate() {
        let stop = hits.get(n + 1).map_or(s.len(), |h| h.0);
        let label = s[*start..start + len].trim().to_string();
        // 後面還有一組時，結尾的分隔不是內容；最後一組的照原文（曲名可能就是「未完，」「甲／」），
        // 前面空一格的斜線、直線才是分隔
        let whole = s[*body..stop].trim();
        let content = if n + 1 < hits.len() {
            whole.trim_end_matches(BETWEEN)
        } else {
            let cut = whole.trim_end_matches(&BETWEEN[..4]);
            if cut.ends_with(char::is_whitespace) {
                cut
            } else {
                whole
            }
        };
        let content = content.trim().to_string();
        if content.is_empty() {
            continue;
        }
        // 標籤連起來的（作曲・編曲）：每一種一張，套用同一組人名；標籤字只寫在第一張
        for (k, kind) in kinds.iter().enumerate() {
            let names = if kind.is_work() {
                vec![CreditName {
                    name: content.clone(),
                    ..CreditName::default()
                }]
            } else {
                split_names(&content)
            };
            out.push(CreditPart {
                kind: *kind,
                label: if k == 0 { label.clone() } else { String::new() },
                names,
                text: content.clone(),
            });
        }
    }
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn kinds(s: &str) -> Vec<(CreditKind, String, Vec<String>)> {
        parse_line(s)
            .unwrap_or_default()
            .into_iter()
            .map(|p| {
                (
                    p.kind,
                    p.label,
                    p.names.into_iter().map(|n| n.name).collect(),
                )
            })
            .collect()
    }

    #[test]
    fn basic_labels_in_several_regions() {
        assert_eq!(
            kinds("作詞：鈴木文"),
            vec![(K::Lyrics, "作詞".into(), vec!["鈴木文".into()])]
        );
        assert_eq!(
            kinds("填詞 : 陳大文"),
            vec![(K::Lyrics, "填詞".into(), vec!["陳大文".into()])]
        );
        assert_eq!(
            kinds("作词 : 王小明"),
            vec![(K::Lyrics, "作词".into(), vec!["王小明".into()])]
        );
        assert_eq!(
            kinds("작사: 김하나"),
            vec![(K::Lyrics, "작사".into(), vec!["김하나".into()])]
        );
        assert_eq!(
            kinds("Lyrics by Lee Min"),
            vec![(K::Lyrics, "Lyrics by".into(), vec!["Lee Min".into()])]
        );
        assert_eq!(
            kinds("唄：星野ミライ"),
            vec![(K::Vocal, "唄".into(), vec!["星野ミライ".into()])]
        );
        assert_eq!(
            kinds("Vocal: DJ-NOVA"),
            vec![(K::Vocal, "Vocal".into(), vec!["DJ-NOVA".into()])]
        );
        assert_eq!(
            kinds("作詞/Lyricist：鈴木文"),
            vec![(K::Lyrics, "作詞/Lyricist".into(), vec!["鈴木文".into()])]
        );
    }

    /// 引號、括號裡的標籤是內容；最後一組結尾的標點照原文；很長的行照樣很快。
    #[test]
    fn labels_inside_quotes_are_content() {
        let texts = |s: &str| -> Vec<(CreditKind, String)> {
            parse_line(s)
                .unwrap_or_default()
                .into_iter()
                .map(|p| (p.kind, p.text))
                .collect()
        };
        assert_eq!(
            texts("曲名：『甲、作曲：乙』"),
            [(K::Title, "『甲、作曲：乙』".into())]
        );
        assert_eq!(
            texts("主題歌：アニメ『合成の窓』、作詞：甲（乙、訳：丙）、作曲：丁"),
            [
                (K::Source, "アニメ『合成の窓』".into()),
                (K::Lyrics, "甲（乙、訳：丙）".into()),
                (K::Music, "丁".into())
            ]
        );
        assert_eq!(texts("曲名：未完，"), [(K::Title, "未完，".into())]);
        assert_eq!(texts("曲名：Wait,"), [(K::Title, "Wait,".into())]);
        assert_eq!(texts("曲名：甲／"), [(K::Title, "甲／".into())]);
        assert_eq!(texts("作詞：甲 /"), [(K::Lyrics, "甲".into())]);
        // 一層一層的括號
        assert_eq!(
            texts("作詞：甲（乙（丙）、作曲：丁）、編曲：戊"),
            [
                (K::Lyrics, "甲（乙（丙）、作曲：丁）".into()),
                (K::Arrange, "戊".into())
            ]
        );
        // 收不起來的括號：照最近的收尾
        assert_eq!(texts("作詞：甲（（乙、作曲：丙）、編曲：丁").len(), 2);
        // 沒有收尾的引號：照樣切
        assert_eq!(texts("作詞：「甲、作曲：乙").len(), 2);
        // 全形、半形的標籤
        assert_eq!(texts("ﾎﾞｰｶﾙ：甲"), [(K::Vocal, "甲".into())]);
        assert_eq!(
            texts("作詞：甲 / ＣＭソング：丁"),
            [(K::Lyrics, "甲".into()), (K::Source, "丁".into())]
        );
        assert_eq!(
            texts("Ｗｏｒｄｓ ＆ Ｍｕｓｉｃ：甲"),
            [(K::Lyrics, "甲".into()), (K::Music, "甲".into())]
        );
        // 曲名就叫「主題歌」的不是作品
        assert!(!is_work_sentence("「主題歌」") && is_work_sentence("「アニメ『窓』主題歌」"));
        assert!(is_work_sentence("アニメ『窓』ＯＰテーマ"));
        let at = std::time::Instant::now();
        for unit in ["あ、", "「", "（（）", "作詞：甲、"] {
            let _ = parse_line(&format!("作詞：{}", unit.repeat(20_000)));
        }
        // 整行都是連起來的標籤、沒有冒號
        for unit in ["作詞・", "作詞／", "作詞、", "words & music / "] {
            let line = unit.repeat(8_000);
            assert!(parse_line(&line).is_none() && !crate::recognize::info::is_credit(&line));
        }
        // 平常約一秒；電腦在忙時會慢幾倍。長度的平方那種慢法是好幾分鐘
        assert!(at.elapsed().as_secs() < 30, "{:?}", at.elapsed());
    }

    #[test]
    fn several_roles_on_one_line_and_merged_labels() {
        assert_eq!(
            kinds("曲 : 甲 / 詞 : 乙 / 編 : 丙"),
            vec![
                (K::Music, "曲".into(), vec!["甲".into()]),
                (K::Lyrics, "詞".into(), vec!["乙".into()]),
                (K::Arrange, "編".into(), vec!["丙".into()]),
            ]
        );
        assert_eq!(
            kinds("作詞・作曲：森ハルト"),
            vec![
                (K::Lyrics, "作詞・作曲".into(), vec!["森ハルト".into()]),
                (K::Music, String::new(), vec!["森ハルト".into()]),
            ]
        );
        assert_eq!(kinds("作詞：甲　作曲：乙").len(), 2);
        assert_eq!(
            kinds("作詞：甲　作曲・編曲：乙"),
            vec![
                (K::Lyrics, "作詞".into(), vec!["甲".into()]),
                (K::Music, "作曲・編曲".into(), vec!["乙".into()]),
                (K::Arrange, String::new(), vec!["乙".into()]),
            ]
        );
        assert_eq!(kinds("詞/曲：丙").len(), 2);
    }

    #[test]
    fn single_char_labels_need_a_colon_and_lyrics_are_left_alone() {
        assert!(parse_line("曲がり角を曲がって").is_none());
        assert!(parse_line("词不达意的夜晚").is_none());
        assert!(parse_line("明るい窓辺で待つ").is_none());
        assert!(
            parse_line("Music is my life").is_none(),
            "拉丁標籤後面直接接字不算"
        );
    }

    #[test]
    fn names_symbols_notes_and_voice_actors() {
        // 名字可含連字號與彎引號、附註括號、縮寫的點（合成的名字）
        let n = split_names("Kumo-RI’ (RAP)、Ao.Ni");
        assert_eq!(
            n[0],
            CreditName {
                name: "Kumo-RI’".into(),
                note: "RAP".into(),
                cv: String::new()
            }
        );
        assert_eq!(n[1].name, "Ao.Ni");
        let c = split_names("ユイ(CV:春野サキ)");
        assert_eq!(
            c[0],
            CreditName {
                name: "ユイ".into(),
                note: String::new(),
                cv: "春野サキ".into()
            }
        );
        assert_eq!(split_names("甲・乙").len(), 1, "「・」不切");
        let cast = parse_line("ユイ(CV:春野サキ)、DJ-NOVA (RAP)").unwrap();
        assert_eq!((cast[0].kind, cast[0].names.len()), (K::Cast, 2));
        assert!(
            parse_line("甲(RAP)、乙").is_none(),
            "沒有聲優、沒有標籤的不算"
        );
        assert_eq!(split_names("A & B").len(), 1, "「&」不切");
        assert_eq!(split_names("甲 / 乙").len(), 2, "前後有空白的斜線切");
        assert_eq!(split_names("XY/ZW").len(), 1, "名字裡的斜線不切");
        let h = split_names("陳大文@某公司");
        assert_eq!(
            (h[0].name.as_str(), h[0].note.as_str()),
            ("陳大文", "某公司")
        );
    }

    #[test]
    fn works_keep_the_whole_text() {
        let p = parse_line("專輯：夏の終わりに - Single").unwrap();
        assert_eq!(p[0].kind, K::Album);
        assert_eq!(p[0].names[0].name, "夏の終わりに - Single");
        assert_eq!(K::Album.icon(), "disc");
    }

    #[test]
    fn labels_after_the_names_and_work_sentences() {
        let loose = |s: &str| parse_loose(s).unwrap_or_default();
        let p = loose("鈴木文 作曲");
        assert_eq!(
            (p[0].kind, p[0].names[0].name.as_str()),
            (K::Music, "鈴木文")
        );
        assert_eq!(loose("森ハルト作詞作曲").len(), 2, "合併的拆成兩種");
        assert_eq!(loose("甲、乙 編曲")[0].names.len(), 2);
        let w = loose("TVアニメ『合成の窓』エンディングテーマ");
        assert_eq!((w[0].kind, w[0].label.as_str()), (K::Source, ""));
        assert_eq!(loose("合成の窓（『合成の窓』OP）")[0].kind, K::Source);
        assert_eq!(loose("アニメ 合成の窓 OP1")[0].kind, K::Source);
        assert_eq!(loose("『合成の窓』OST")[0].kind, K::Source);
        for s in ["「Red」", "「Lost」", "「Stop」", "「夢」", "ドラマ Lost"] {
            assert!(!is_work_sentence(s), "{s}");
        }
        assert_eq!(kinds("作曲︰甲").len(), 1, "直排用的冒號");
        assert_eq!(kinds("中国語歌詞翻訳：甲")[0].0, K::Translate);
        for s in [
            "作曲",
            "「窓」を描いて",
            "主題歌を口ずさむ",
            "窓辺で待つよ。作曲",
        ] {
            assert!(parse_loose(s).is_none(), "{s}");
        }
    }

    #[test]
    fn odd_input_never_panics() {
        for s in [
            "",
            "：",
            "作詞：",
            "作詞：：：",
            "(((",
            "曲：(",
            "CV",
            "@",
            "／／／",
            "作詞\u{3000}：\u{3000}",
        ] {
            let _ = parse_line(s);
            let _ = parse_loose(s);
            let _ = split_names(s);
        }
    }
}
