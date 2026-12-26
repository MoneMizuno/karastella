//! 斷詞引擎：Lindera 6.2.0＋IPADIC（design/auto-reading §2.6）。
//!
//! 辭典與逐字讀音資料由 `cargo xtask dict` 建好，放在程式資料夾的 `dictionary/`（`ipadic/`、`furigana/`、`SHA256SUMS`）。
//! 載入（[`load`]）：每個檔經沙箱的 `read_any` 讀進記憶體（有上限，不用記憶體映射），照 `SHA256SUMS` 核對，
//! **用的就是核對過的那一份位元組**（不再從路徑重讀）；再交給 Lindera 從位元組組辭典。spike 實測壞掉的辭典檔
//! 會讓 Lindera panic 或默默給錯結果，所以雜湊不符、少檔都回 [`LoadError`]；組辭典與斷詞外面另包 panic 攔截當第二道防線。
//! 第一次用到時在背景載入（約 60 MB、零點幾秒到一兩秒）由呼叫的一方負責。

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::Arc;

use lindera::mode::Mode;
use lindera::segmenter::Segmenter;
use lindera_dictionary::dictionary::Dictionary;
use lindera_dictionary::dictionary::character_definition::CharacterDefinition;
use lindera_dictionary::dictionary::connection_cost_matrix::ConnectionCostMatrix;
use lindera_dictionary::dictionary::metadata::Metadata;
use lindera_dictionary::dictionary::prefix_dictionary::PrefixDictionary;
use lindera_dictionary::dictionary::unknown_dictionary::UnknownDictionary;
use sha2::{Digest, Sha256};

use super::blocks::hiragana;
use super::furigana::Furigana;
use super::guess::{Analyzer, Token};

/// 辭典資料夾裡一定要有、而且要核對的檔（`SHA256SUMS` 裡的路徑）。
pub const FILES: [&str; 10] = [
    "ipadic/metadata.json",
    "ipadic/char_def.bin",
    "ipadic/matrix.mtx",
    "ipadic/dict.trie",
    "ipadic/dict.valsidx",
    "ipadic/dict.vals",
    "ipadic/dict.wordsidx",
    "ipadic/dict.words",
    "ipadic/unk.bin",
    "furigana/JmdictFurigana.txt",
];
/// 每個檔的上限（最大的 dict.words 約 20 MB、JmdictFurigana.txt 約 12 MB）。
const MAX_FILE: u64 = 64 * 1024 * 1024;
const MAX_SUMS: u64 = 64 * 1024;
/// 一次斷詞的上限（字元）；歌詞一行遠小於此，超過的不推。
const MAX_TEXT: usize = 4096;

/// 載入失敗。畫面上一律說明「辭典檔損壞或不完整，請重新安裝 {app}」（§2.6），細節進記錄檔。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadError {
    /// 少檔或讀不到（路徑或原因）。
    Missing(String),
    /// 雜湊不符、清單壞了、或 Lindera 組不起來（哪一個檔、原因）。
    Broken(String),
    /// 呼叫端取消了（[`load_with`] 的進度回呼回 false）。
    Cancelled,
}

/// 載入好的引擎：斷詞器＋逐字讀音資料。`Arc` 包好可以跨執行緒共用。
pub struct Engine {
    segmenter: Segmenter,
    furigana: Furigana,
    /// 逐字讀音資料不能用的原因（少檔、雜湊不符…）；可以用時 None
    furigana_problem: Option<String>,
}

impl Engine {
    /// 逐字讀音資料壞了的原因：讀音照整個漢字塊寫、不拆到每個字（design/auto-reading §2.6）；可以用時 None。
    #[must_use]
    pub fn furigana_problem(&self) -> Option<&str> {
        self.furigana_problem.as_deref()
    }

    /// 逐字讀音資料（[`super::blocks_for`] 用）。
    #[must_use]
    pub fn furigana(&self) -> &Furigana {
        &self.furigana
    }

    /// 同一個寫法在辭典裡有哪些讀法（平假名、去重複）。6.2.0 沒有多個候選，用這個代替（§2.2）。
    fn readings_of(&self, surface: &str) -> BTreeSet<String> {
        let dict = &self.segmenter.dictionary;
        let mut set = BTreeSet::new();
        for e in dict.prefix_dictionary.find_surface(surface) {
            let d = dict.word_details(e.word_id().id() as usize);
            if let Some(r) = d.get(7)
                && *r != "*"
                && !r.is_empty()
            {
                set.insert(hiragana(r));
            }
        }
        set
    }

    fn analyze_inner(&self, text: &str) -> Option<Vec<Token>> {
        let tokens = self.segmenter.segment(Cow::Borrowed(text)).ok()?;
        // 位元組位置 → 字（純量值）索引
        let mut idx = vec![0usize; text.len() + 1];
        let mut n = 0;
        for (b, c) in text.char_indices() {
            idx[b] = n;
            n += 1;
            for k in 1..c.len_utf8() {
                idx[b + k] = n;
            }
        }
        idx[text.len()] = n;
        let mut out = Vec::with_capacity(tokens.len());
        for mut t in tokens {
            let (from, to) = (idx[t.byte_start], idx[t.byte_end]);
            let surface = t.surface.to_string();
            let reading = if t.word_id.is_unknown() {
                None
            } else {
                t.details()
                    .get(7)
                    .filter(|r| **r != "*" && !r.is_empty())
                    .map(|r| hiragana(r))
            };
            let alternatives = match &reading {
                Some(r) => self
                    .readings_of(&surface)
                    .into_iter()
                    .filter(|x| x != r)
                    .collect(),
                None => Vec::new(),
            };
            out.push(Token {
                from,
                to,
                reading,
                alternatives,
            });
        }
        Some(out)
    }
}

impl Analyzer for Engine {
    fn analyze(&self, text: &str) -> Option<Vec<Token>> {
        if text.chars().count() > MAX_TEXT {
            return None;
        }
        catch_unwind(AssertUnwindSafe(|| self.analyze_inner(text)))
            .ok()
            .flatten()
    }
}

fn hex(b: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut s = String::with_capacity(b.len() * 2);
    for x in b {
        let _ = write!(s, "{x:02x}");
    }
    s
}

fn read(dir: &Path, rel: &str, max: u64) -> Result<Vec<u8>, LoadError> {
    crate::sandbox::read_any(&dir.join(rel), max)
        .map_err(|e| LoadError::Missing(format!("{rel}：{e:?}")))
}

/// 讀 `SHA256SUMS`（`<64 位十六進位> <路徑>` 一行一個）。
fn sums(dir: &Path) -> Result<Vec<(String, String)>, LoadError> {
    let b = read(dir, "SHA256SUMS", MAX_SUMS)?;
    let t = String::from_utf8(b).map_err(|_| LoadError::Broken("SHA256SUMS 不是 UTF-8".into()))?;
    let mut out = Vec::new();
    for line in t.lines().filter(|l| !l.trim().is_empty()) {
        let (h, p) = line
            .split_once("  ")
            .ok_or_else(|| LoadError::Broken(format!("SHA256SUMS 的這一行看不懂：{line}")))?;
        if h.len() != 64 || !h.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err(LoadError::Broken(format!("SHA256SUMS 的雜湊格式不對：{p}")));
        }
        out.push((h.to_ascii_lowercase(), p.trim().to_string()));
    }
    Ok(out)
}

/// 讀一個檔並照清單核對。
fn verified(dir: &Path, list: &[(String, String)], rel: &str) -> Result<Vec<u8>, LoadError> {
    let want = list
        .iter()
        .find(|(_, p)| p == rel)
        .map(|(h, _)| h.as_str())
        .ok_or_else(|| LoadError::Broken(format!("SHA256SUMS 沒有 {rel}")))?;
    let b = read(dir, rel, MAX_FILE)?;
    if hex(&Sha256::digest(&b)) != want {
        return Err(LoadError::Broken(format!("{rel} 的雜湊不符")));
    }
    Ok(b)
}

/// 從辭典資料夾（程式資料夾的 `dictionary/`）載入。
///
/// # Errors
/// 少檔、讀不到、雜湊不符、清單壞了或 Lindera 組不起來，回 [`LoadError`]（不 panic）。
pub fn load(dir: &Path) -> Result<Arc<Engine>, LoadError> {
    load_with(dir, &mut |_| true)
}

/// 同 [`load`]，附進度（0～1：讀檔與核對佔九成、組辭典一成；照檔的個數算）。回呼回 false＝取消（[`LoadError::Cancelled`]）。
///
/// # Errors
/// 同 [`load`]；取消時回 [`LoadError::Cancelled`]。
pub fn load_with(
    dir: &Path,
    progress: &mut dyn FnMut(f64) -> bool,
) -> Result<Arc<Engine>, LoadError> {
    if !progress(0.0) {
        return Err(LoadError::Cancelled);
    }
    let list = sums(dir)?;
    let mut bytes = Vec::with_capacity(FILES.len());
    #[allow(clippy::cast_precision_loss)]
    // 最後一個是逐字讀音資料：壞了照樣能推，只是不拆到每個字
    let mut furigana_problem = None;
    for (i, rel) in FILES.iter().enumerate() {
        match verified(dir, &list, rel) {
            Ok(b) => bytes.push(b),
            Err(LoadError::Missing(e) | LoadError::Broken(e)) if i + 1 == FILES.len() => {
                furigana_problem = Some(e);
                bytes.push(Vec::new());
            }
            Err(e) => return Err(e),
        }
        if !progress(0.9 * (i + 1) as f64 / FILES.len() as f64) {
            return Err(LoadError::Cancelled);
        }
    }
    let furigana_text = String::from_utf8(bytes.pop().unwrap_or_default()).unwrap_or_else(|_| {
        furigana_problem = Some("JmdictFurigana.txt 不是 UTF-8".into());
        String::new()
    });
    let [
        meta,
        chardef,
        matrix,
        trie,
        valsidx,
        vals,
        wordsidx,
        words,
        unk,
    ]: [Vec<u8>; 9] = bytes
        .try_into()
        .map_err(|_| LoadError::Broken("辭典檔的數目不對".into()))?;
    let built = catch_unwind(AssertUnwindSafe(move || -> Result<Engine, String> {
        let metadata = Metadata::load(&meta).map_err(|e| format!("metadata.json：{e}"))?;
        metadata
            .validate_format_version()
            .map_err(|e| format!("辭典格式的版本：{e}"))?;
        let dictionary = Dictionary {
            prefix_dictionary: Arc::new(
                PrefixDictionary::load(trie, valsidx, vals, wordsidx, words)
                    .map_err(|e| format!("dict.*：{e}"))?,
            ),
            connection_cost_matrix: Arc::new(
                ConnectionCostMatrix::load(matrix).map_err(|e| format!("matrix.mtx：{e}"))?,
            ),
            character_definition: Arc::new(
                CharacterDefinition::load(&chardef).map_err(|e| format!("char_def.bin：{e}"))?,
            ),
            unknown_dictionary: Arc::new(
                UnknownDictionary::load(&unk).map_err(|e| format!("unk.bin：{e}"))?,
            ),
            metadata: Arc::new(metadata),
        };
        Ok(Engine {
            segmenter: Segmenter::new(Mode::Normal, dictionary, None),
            furigana: Furigana::parse(&furigana_text),
            furigana_problem,
        })
    }));
    match built {
        Ok(Ok(e)) => {
            progress(1.0);
            Ok(Arc::new(e))
        }
        Ok(Err(e)) => Err(LoadError::Broken(e)),
        Err(_) => Err(LoadError::Broken("組辭典時引擎中斷（panic）".into())),
    }
}
