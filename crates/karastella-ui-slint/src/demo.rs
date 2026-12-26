//! 示範（桌面與 Android 共用；桌面的入口在 `src/bin/lyrics_demo.rs`，Android 的在 `android.rs` 的 `android_main`）：讀一首 LRC（沒給檔名時用記憶體裡的合成樣本）、用 karastella-audio 播「每個字開始時一聲短嗶」，
//! 桌面歌詞逐字掃光（Slint）。聽得出掃光和嗶聲有沒有對上；畫面間隔與對時誤差每秒印到標準輸出（遠端不截圖）。
//!
//! 用法：`cargo run --release --bin lyrics-demo [-- <歌詞.lrc>] [--audio <音檔>] [--config <karastella.toml>] [--overlay]`（在工作目錄）。播完自己結束。
//! `--audio`：播那個音檔（整首解碼），歌詞沒給時照歌詞探索找（工作目錄、同名檔、內嵌標籤）。
//! 視窗模式的按鍵：空白鍵暫停／繼續、← → 往前／往後跳 5 秒。
//! `--skin <資料夾>`：套用樣式包（你的設定蓋在它上面；附的字型註冊進 Slint 的字型集合）。
//! `--overlay`：桌面歌詞模式（無邊框、透明底、永遠在最上層、滑鼠穿透；播完自己結束）。
//! `--config`：照那份設定檔（改了會即時套用） `[overlay]` 的字級、配色、角色樣式畫（和 CLI 一樣，不加就不讀設定檔）。
//! 位置的來源照播放器外掛的做法：每 15 ms 讀一次播放器的位置交給 Follower。

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use crate::{LyricsTimeline, LyricsView, SlintHost, Timing};
use karastella_audio::player::Command;
#[cfg(not(target_os = "android"))]
use karastella_audio::player::Player;
use karastella_audio::sound::{Beeps, Sound};
use karastella_core::display::{Display, SongInterlude};
use karastella_view::follow::Follower;
use karastella_view::present::Presenter;
use karastella_view::shown::{Shown, hint_texts, total_offset};
use slint::ComponentHandle;

/// 多久把播放器的位置交給畫面一次。
const FEED: Duration = Duration::from_millis(15);

/// 合成的示範歌詞（不是任何歌；和使用手冊的示範歌曲同一首，取沒有同字異讀的六句）：每行 3.6 秒、每個單位 300 ms，漢字帶 @Ruby。
/// 手機版第一次打開、還沒選歌時播的就是它。
fn sample_lrc() -> String {
    let lines: [&[&str]; 6] = [
        &["星空", "に", "歌", "が", "ひ", "と", "つ", "灯", "る"],
        &["小", "さ", "な", "声", "で", "呼", "び", "か", "け", "た"],
        &["言葉", "は", "や", "が", "て", "光", "に", "な", "り"],
        &["長", "い", "夜", "を", "越", "え", "て", "い", "く"],
        &["名前", "も", "知", "ら", "な", "い", "誰", "か", "ま", "で"],
        &[
            "こ", "の", "歌", "が", "そ", "っ", "と", "届", "い", "た", "ら",
        ],
    ];
    let ruby = [
        ("星空", "ほしぞら"),
        ("歌", "うた"),
        ("灯", "とも"),
        ("小", "ちい"),
        ("声", "こえ"),
        ("呼", "よ"),
        ("言葉", "ことば"),
        ("光", "ひかり"),
        ("長", "なが"),
        ("夜", "よる"),
        ("越", "こ"),
        ("名前", "なまえ"),
        ("知", "し"),
        ("誰", "だれ"),
        ("届", "とど"),
    ];
    let mut s = String::new();
    for (i, (k, r)) in ruby.iter().enumerate() {
        s.push_str(&format!("@Ruby{}={k},{r}\n", i + 1));
    }
    let ts = |ms: u32| {
        format!(
            "{:02}:{:02}.{:02}",
            ms / 60_000,
            ms / 1000 % 60,
            ms % 1000 / 10
        )
    };
    for (li, units) in lines.iter().enumerate() {
        let start = 5_000 + li as u32 * 3_600;
        s.push_str(&format!("[{}]", ts(start)));
        for (ui, u) in units.iter().enumerate() {
            s.push_str(&format!("<{}>{u}", ts(start + ui as u32 * 300)));
        }
        s.push_str(&format!("<{}>\n", ts(start + units.len() as u32 * 300)));
    }
    s
}

fn percentile(v: &mut [f64], p: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    v[((v.len() - 1) as f64 * p).round() as usize]
}

/// App 自己的播放器在線路上報的名稱（浮動歌詞照它查播放器偏移；App 內建的歌詞用同一個，兩邊才對得齊）。
/// 改名前是 "kotonoha"（新套件是全新的 App，沒有舊設定要認）。
pub(crate) const APP_PLAYER: &str = "karastella";

/// 設定檔的上限（和核心讀設定檔一樣當作小檔）。
const CONFIG_MAX_BYTES: u64 = 1 << 20;

/// 讀設定檔的內容（壞檔照內建，診斷印出來）。
fn parse_config(bytes: &[u8]) -> karastella_core::settings::Layer {
    let loaded = karastella_core::settings::parse_global(bytes);
    for d in &loaded.diagnostics {
        crate::say!("設定檔：{} {}", d.code, d.message);
    }
    loaded.layer
}

/// 示範的參數。
#[derive(Default)]
pub struct Args {
    /// 歌詞檔（None：有音檔時照歌詞探索找，沒有音檔時用記憶體裡的合成樣本）。
    pub lyrics: Option<String>,
    /// 音檔（None：播「每個字開始時一聲短嗶」）。
    pub audio: Option<String>,
    /// 設定檔（`karastella.toml`）。
    pub config: Option<String>,
    /// 桌面歌詞模式。
    pub overlay: bool,
    /// 樣式包的資料夾。
    pub skin: Option<String>,
    /// 一開就進打點畫面（桌面開發用的 `--tap`）。
    pub tap: bool,
    /// 測試用：照時間模擬打點畫面的操作（`動作@毫秒`；動作：`press`、`undo`、`redo`、`save`、`back`、`tap`、
    /// `target<0～3>`、`quit`）。不看畫面也能用真正的播放器時鐘跑完整流程。
    pub simulate_tap: Vec<(String, u64)>,
}

/// 一輪示範結束之後要做什麼。
pub enum Next {
    /// 結束（播完、關掉）。
    Done,
    /// 換成這些檔重新開一輪（Android：選檔畫面選好的、App 開著時分享進來的；已經存進 `opened/`）。
    Open(Vec<std::path::PathBuf>),
}

/// 算得出的音檔副檔名（照 karastella-audio 解得了的，不含 Opus；小寫比）。
const AUDIO_EXTS: &[&str] = &["mp3", "flac", "wav", "ogg", "m4a", "aac", "mp4"];

/// 從一個資料夾裡的檔名挑：第一個（照名稱排序）音檔、有沒有 `karastella.toml`（Android 的示範）。
pub fn pick_from_names(names: &[String]) -> (Option<String>, bool) {
    let mut audio: Vec<&String> = names
        .iter()
        .filter(|n| {
            std::path::Path::new(n.as_str())
                .extension()
                .is_some_and(|e| {
                    AUDIO_EXTS.contains(&e.to_string_lossy().to_ascii_lowercase().as_str())
                })
        })
        .collect();
    audio.sort();
    let config = names.iter().any(|n| n == "karastella.toml");
    (audio.first().map(|s| (*s).clone()), config)
}

/// 照資料夾決定示範的參數（僅讀取檔名；音檔、設定都在那個資料夾）。
pub fn args_from_dir(dir: &std::path::Path) -> Args {
    let names: Vec<String> = std::fs::read_dir(dir)
        .map(|it| {
            it.filter_map(Result::ok)
                .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    let (audio, config) = pick_from_names(&names);
    Args {
        audio: audio.map(|a| dir.join(a).to_string_lossy().into_owned()),
        config: config.then(|| dir.join("karastella.toml").to_string_lossy().into_owned()),
        ..Args::default()
    }
}

/// 沒有檔名時：網址的最後一段（解不出來時 `file<序號>`）。
pub fn fallback_name(uri: &str, k: usize) -> String {
    uri.rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .map_or_else(|| format!("file{k}"), str::to_string)
}

/// 存檔用的名稱：照核心的檔名規則（各平台都要能開），不合規則的字換成「_」，還是不行就 `file<序號>`。
pub fn safe_name(name: &str, k: usize) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if matches!(c, '\\' | '/' | ':' | '<' | '>' | '"' | '|' | '?' | '*')
                || (c as u32) < 0x20
            {
                '_'
            } else {
                c
            }
        })
        .collect();
    let cleaned = cleaned.trim_end_matches(['.', ' ']).to_string();
    if karastella_core::sandbox::check_name(&cleaned).is_ok()
        && karastella_core::sandbox::check_new_name(&cleaned).is_ok()
    {
        cleaned
    } else {
        format!("file{k}")
    }
}

/// 找不到歌詞時照樣播（新版的播放器，功能 app-next）；桌面與陽春版照舊回錯（選來的歌開不了時入口會說原因）。
const MISSING_LYRICS_PLAY: bool = cfg!(feature = "app-next");

/// 歌詞的文件：`missing`（找不到歌詞、照樣播）＝空文件（一條沒有行的主軌）；其他和 Qt 版的 `Session.open`、
/// 浮動歌詞（`songlyrics::build`）走同一條路（核心的 `open_lyrics_with`）：偵測、讀檔、讀完之後的辨識（自動分軌：
/// 同一個時間的假名行認成讀音，照設定的 `[recognize]`）、這首記住的設定（`config_dir` 的 records/lyrics.json）。
/// 讀音顯示是ルビ時，雙行寫法的假名行也要變成ルビ——之前這裡只偵測＋讀檔、沒有辨識，
/// 假名行留成同時開始的另一行（畫成同時歌詞）。
fn lyrics_doc(
    bytes: &[u8],
    ext: &str,
    missing: bool,
    layer: Option<&karastella_core::settings::Layer>,
    config_dir: Option<&std::path::Path>,
) -> Result<(karastella_core::ir::Document, SongInterlude), Box<dyn std::error::Error>> {
    use karastella_core::edit::open::{OpenFailure, OpenRequest, open_lyrics_with};
    use karastella_core::edit::songrecord::SongRecord;
    use karastella_core::settings::files::{RecordKind, load_records};
    if missing {
        return Ok((
            karastella_core::ir::Document::new_empty(),
            SongInterlude::default(),
        ));
    }
    let settings =
        karastella_core::settings::Settings::resolve(&layer.into_iter().collect::<Vec<_>>());
    let records = config_dir
        .and_then(|d| karastella_core::sandbox::ConfigDir::open(d, false).ok())
        .map(|d| load_records(&d, RecordKind::Lyrics));
    let lookup = |key: &serde_json::Map<String, serde_json::Value>| {
        records
            .as_ref()
            .and_then(|r| r.get(key))
            .and_then(|e| SongRecord::from_value(&e.value))
    };
    let req = OpenRequest {
        bytes: bytes.to_vec(),
        ext: ext.to_string(),
        ..OpenRequest::default()
    };
    match crate::ext::with_host(|host| open_lyrics_with(host, &settings, &req, &lookup)) {
        // 建成工作階段：這首記住的「還原過的辨識」與間奏標記由核心套上（和浮動歌詞一樣）
        Ok(o) => {
            let s = karastella_core::edit::session::Session::from_opened(o, bytes.to_vec());
            Ok((s.document().clone(), s.song_interlude().clone()))
        }
        Err(OpenFailure::Unknown(_)) => Err(crate::tc("Lyrics", "", "無法辨識歌詞檔的格式").into()),
        Err(OpenFailure::Read(e)) => Err(crate::codes::code_text(&e.code, &e.args).into()),
        Err(OpenFailure::Unavailable { format, .. }) => {
            Err(crate::tf("Document", "無法使用此格式所需的擴充外掛：{0}", &[&format]).into())
        }
    }
}

thread_local! {
    /// App 內建歌詞上一輪的（音檔, 本首微調）：同一首重新開始時沿用（PV-480）
    static APP_NUDGE: RefCell<Option<(Option<String>, i64)>> = const { RefCell::new(None) };
}

/// 只有歌詞、沒有音檔時聽的短嗶：每一行、每個字的開始各一聲，最後一個時間之後再兩秒。
fn beeps(doc: &karastella_core::ir::Document) -> Beeps {
    let lines = || doc.tracks.first().into_iter().flat_map(|t| &t.lines);
    let mut starts: Vec<u32> = lines()
        .flat_map(|l| {
            l.start
                .into_iter()
                .chain(l.words.iter().filter_map(|w| w.start))
        })
        .map(|m| m.get())
        .collect();
    starts.sort_unstable();
    starts.dedup();
    let last = lines()
        .filter_map(|l| l.end.map(|m| m.get()))
        .chain(starts.last().copied())
        .max()
        .unwrap_or(0);
    Beeps {
        at_ms: starts,
        length_ms: last.saturating_add(2_000),
    }
}

/// 跑示範。播完自己結束；Android 上選了別的檔時結束這一輪、回傳那些檔（[`Next::Open`]）。
pub fn run(args: Args) -> Result<Next, Box<dyn std::error::Error>> {
    let Args {
        lyrics: path,
        audio,
        config,
        overlay,
        skin,
        tap: tap_at_start,
        simulate_tap,
    } = args;
    // 設定：有給設定檔才讀（壞檔照內建，診斷印出來）
    let mut config_bytes = None;
    let layer = match &config {
        Some(c) => {
            let bytes =
                karastella_core::sandbox::read_any(std::path::Path::new(c), CONFIG_MAX_BYTES)
                    .map_err(|e| format!("讀不到設定檔：{e:?}"))?;
            let layer = parse_config(&bytes);
            config_bytes = Some(bytes);
            Some(layer)
        }
        None => None,
    };
    // 設定寫了 mode 就照它（ktv＝透明桌面歌詞、window＝視窗樣式）；沒寫照命令列的 --overlay。
    // 要在選後端之前決定（透明桌面歌詞的視窗建立時就不搶焦點、不上工作列）；樣式包不能設 mode
    let overlay = karastella_view::look::look(layer.as_ref().and_then(|l| l.get(&["overlay"])))
        .ktv
        .unwrap_or(overlay);
    // 再選後端（樣式包的字型要註冊進 Slint 的字型集合）
    #[cfg(not(target_os = "android"))]
    crate::select_backend(overlay)?;
    // 程式附的字型（明體包）與使用者字型資料夾（設定資料夾的 fonts/）：建字型表之前註冊（font-library §1）
    #[cfg(not(target_os = "android"))]
    {
        let dir = config
            .as_deref()
            .map(std::path::Path::new)
            .and_then(std::path::Path::parent);
        let got = crate::register_font_folders(dir);
        if !got.is_empty() {
            crate::say!("註冊的字型：{}", got.join("、"));
        }
    }
    // 樣式包（有給的話）：你的設定蓋在它上面。Android 沒有命令列：照設定的 `[overlay] skin`
    // （內建的編進程式、App 資料夾 skins/；和浮動歌詞同一個），設定檔改了就重找
    #[cfg(target_os = "android")]
    let skin_fixed = skin.is_some();
    #[cfg(target_os = "android")]
    let skin_home: Option<std::path::PathBuf> = config
        .as_deref()
        .and_then(|c| std::path::Path::new(c).parent())
        .map(std::path::Path::to_path_buf);
    let skin_overlay = match &skin {
        Some(d) => Some(crate::load_skin(std::path::Path::new(d))?),
        #[cfg(target_os = "android")]
        None => skin_home
            .as_deref()
            .and_then(|d| crate::android::skin_overlay(d, layer.as_ref())),
        #[cfg(not(target_os = "android"))]
        None => None,
    };
    #[cfg(target_os = "android")]
    let mut skin_id = crate::skin_id_of(layer.as_ref());
    let layer = match &skin_overlay {
        Some(o) => Some(crate::skinned(layer.as_ref(), o)),
        None => layer,
    };
    let look = crate::look_for(layer.as_ref());
    // 延遲校正用（打點畫面）：記著的校正量在設定裡、存的時候寫回設定檔所在的資料夾
    let (calib_layer, calib_config) = (layer.clone(), config.clone());
    crate::say!("配色：未唱 {}、已唱 {}", look.unsung, look.sung);
    // 音檔（有給的話）：整首解碼
    let audio_pcm = match &audio {
        Some(a) => {
            let t0 = std::time::Instant::now();
            // Android 換歌：直接解成上一輪輸出流的取樣率（邊解碼邊轉，結果和解完再轉一樣）
            #[cfg(target_os = "android")]
            let target = crate::android::kept_rate();
            #[cfg(not(target_os = "android"))]
            let target = None;
            let (pcm, source_rate) = crate::song::load_audio_at(std::path::Path::new(a), target)?;
            crate::say!(
                "音檔：{a}（{source_rate} Hz、{} 聲道、{:.1} 秒；讀檔與解碼{} {} ms）",
                pcm.channels,
                pcm.frames() as f64 / f64::from(pcm.sample_rate.max(1)),
                if pcm.sample_rate == source_rate {
                    String::new()
                } else {
                    format!("（同時轉成 {} Hz）", pcm.sample_rate)
                },
                t0.elapsed().as_millis()
            );
            Some(pcm)
        }
        None => None,
    };
    // 讀歌詞（經核心的沙箱閘門，任何位置都唯讀）：給了檔名就用它；有音檔時照歌詞探索；都沒有用合成樣本
    let (bytes, ext, lyrics_name, missing) = match (&path, &audio) {
        (Some(p), _) => (
            karastella_core::sandbox::read_any(
                std::path::Path::new(p),
                crate::song::LYRICS_MAX_BYTES,
            )
            .map_err(|e| format!("讀不到歌詞檔：{e:?}"))?,
            std::path::Path::new(p)
                .extension()
                .map(|e| e.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_else(|| "lrc".to_string()),
            std::path::Path::new(p).file_name().map_or_else(
                || "lyrics.lrc".to_string(),
                |n| n.to_string_lossy().into_owned(),
            ),
            false,
        ),
        (None, Some(a)) => {
            let workdir = std::env::current_dir().ok();
            // 存檔用的名稱：音檔的主檔名＋歌詞的副檔名（內嵌標籤的歌詞也存成獨立的檔）
            let stem = std::path::Path::new(a).file_stem().map_or_else(
                || "lyrics".to_string(),
                |s| s.to_string_lossy().into_owned(),
            );
            // 新版（Android）：和浮動歌詞同一套歌詞探索＋改選歌詞記住的那一份
            #[cfg(all(target_os = "android", feature = "app-next"))]
            let found = workdir
                .as_deref()
                .and_then(|d| crate::android::find_lyrics_full(std::path::Path::new(a), d));
            #[cfg(not(all(target_os = "android", feature = "app-next")))]
            let found = crate::song::find_lyrics(std::path::Path::new(a), workdir);
            match found {
                Some(f) => {
                    crate::say!("歌詞：{}", f.from);
                    let name = format!("{stem}.{}", f.ext);
                    (f.bytes, f.ext, name, false)
                }
                // 新版的播放器：找不到歌詞也照樣播（歌詞區由播放器畫面寫「找不到」；player.md §1.1）
                None if MISSING_LYRICS_PLAY => {
                    crate::say!("歌詞：找不到（照樣播）");
                    (Vec::new(), "lrc".to_string(), format!("{stem}.lrc"), true)
                }
                None => {
                    return Err(
                        "找不到此歌曲的歌詞（工作目錄、音檔旁的同名檔與內嵌標籤中均沒有）".into(),
                    );
                }
            }
        }
        (None, None) => (
            sample_lrc().into_bytes(),
            "lrc".to_string(),
            "sample.lrc".to_string(),
            false,
        ),
    };
    // 歌詞資料夾正在改名，找的時候跳過了它：改完再載入一次（找到的可能是別的地方的那一份）
    #[cfg(all(target_os = "android", feature = "app-next"))]
    if audio.is_some() && crate::shared_lyrics::SHARED.take_missed() {
        crate::say!("歌詞資料夾正在改名：改完再載入歌詞");
        if missing {
            // 這時還沒選好介面語言：畫面起來之後再說
            let _ = slint::invoke_from_event_loop(|| {
                crate::intent::toast(&crate::tc(
                    "Player",
                    "",
                    "正在更新歌詞資料夾，完成後將自動載入歌詞。",
                ));
            });
        }
        crate::android::reload_when_ready(None, None);
    }
    // 打點畫面用的原檔：開打點畫面時才照核心的開檔（偵測、讀、自動分軌）開成編輯的工作階段
    let tap_source = Rc::new((bytes.clone(), ext.clone(), lyrics_name));
    let config_dir = config
        .as_deref()
        .and_then(|c| std::path::Path::new(c).parent());
    let (doc, interlude) = match lyrics_doc(&bytes, &ext, missing, layer.as_ref(), config_dir) {
        Ok(d) => {
            // 外掛還沒編好、先照內建格式開的：編好之後認成別的格式才重新載入
            #[cfg(target_os = "android")]
            if !missing && crate::ext::missed() {
                let format =
                    |d: &karastella_core::ir::Document| d.source.as_ref().map(|s| s.format.clone());
                let (src, l, dir, was) = (
                    tap_source.clone(),
                    layer.clone(),
                    config_dir.map(std::path::Path::to_path_buf),
                    format(&d.0),
                );
                crate::android::reload_when_ready(
                    path.as_ref()
                        .filter(|_| audio.is_none())
                        .map(std::path::PathBuf::from),
                    Some(Box::new(move || {
                        lyrics_doc(&src.0, &src.1, false, l.as_ref(), dir.as_deref())
                            .is_ok_and(|n| format(&n.0) != was)
                    })),
                );
            }
            d
        }
        // 手機：歌詞讀不了也照樣播、說原因（回錯誤的話，App 資料夾裡的那一首會讓 App 直接結束）
        #[cfg(target_os = "android")]
        Err(e) if audio.is_some() => {
            crate::say!("歌詞讀不了（照樣播）：{e}");
            if crate::ext::missed() {
                // 這時還沒選好介面語言：畫面起來之後再說
                let _ = slint::invoke_from_event_loop(|| {
                    crate::intent::toast(&crate::tc(
                        "Player",
                        "",
                        "擴充外掛仍在準備中，完成後將自動重新載入歌詞。",
                    ));
                });
                crate::android::reload_when_ready(None, None);
            } else {
                crate::intent::toast(&e.to_string());
            }
            (
                karastella_core::ir::Document::new_empty(),
                SongInterlude::default(),
            )
        }
        Err(e) => return Err(e),
    };
    // 這首記住的設定（依音檔：漢字當作、間奏門檻；依歌詞檔：Studio 標的間奏與門檻），和浮動歌詞同一套順序
    let (song_cjk, song_gap) = {
        let song = karastella_core::discovery::Song {
            path: audio.clone(),
            ..karastella_core::discovery::Song::default()
        };
        let cd = config_dir.and_then(|d| karastella_core::sandbox::ConfigDir::open(d, false).ok());
        let (cjk, gap) = crate::songlyrics::song_prefs(cd.as_ref(), &song);
        (crate::songlyrics::cjk_of(&cjk), gap.or(interlude.gap_ms))
    };
    let marks = interlude.marks;
    // 顯示選項照設定（karastella-view::shown；提示文字先用繁中原文）。沒給設定檔時前奏倒數的門檻放寬到 3 秒，
    // 合成樣本（第一句前空 5 秒）才看得到倒數（PV-84 的預設是 5 秒）
    let mut shown = Shown::from_settings(layer.as_ref());
    if layer.is_none() {
        shown.countdown_ms = Some(3_000);
    }
    let hints = hint_texts(shown.hint, &shown.hint_text, "", "", &|s: &str| {
        crate::tc("InterludeHint", "", s)
    });
    let duration_ms = audio_pcm
        .as_ref()
        .map(|p| (p.frames() as f64 * 1000.0 / f64::from(p.sample_rate.max(1))) as i64);
    let opts = shown.options(&doc, duration_ms, song_cjk, song_gap, hints, marks.clone());
    let display = Display::build(&doc, &opts);
    crate::note_singers_marked(display.singers_marked);
    // 打點畫面回到顯示時照打過的時間重算（設定照開始時的那一層）
    let display_layer = layer.clone();
    // 偏移（設定的 [overlay] offset_ms＋這個播放器的）：原本只有浮動歌詞套用；display_layer 下面會移進閉包，先算好
    let app_offset = total_offset(layer.as_ref(), Some(APP_PLAYER), 0) as f64;
    let tap_marks = marks.clone();
    let rebuild = move |d: &karastella_core::ir::Document| {
        let mut shown = Shown::from_settings(display_layer.as_ref());
        if display_layer.is_none() {
            shown.countdown_ms = Some(3_000);
        }
        let hints = hint_texts(shown.hint, &shown.hint_text, "", "", &|s: &str| {
            crate::tc("InterludeHint", "", s)
        });
        Display::build(
            d,
            &shown.options(d, duration_ms, song_cjk, song_gap, hints, tap_marks.clone()),
        )
    };
    let doc = Rc::new(doc);

    // 有音檔就播它；沒有就每個字開始時一聲短嗶（1 kHz、40 ms）
    let (pcm, end_ms) = if let Some(p) = audio_pcm {
        let end = (p.frames() * 1000 / u64::from(p.sample_rate.max(1))) as u32;
        (Sound::from(p), end)
    } else {
        let b = beeps(&doc);
        let end_ms = b.length_ms;
        (Sound::from(b), end_ms)
    };
    // Android：上一輪留著的播放器換歌沿用（輸出流不關，切歌不必重開、不必空轉；android::player_for）
    #[cfg(target_os = "android")]
    let (player, reused) = {
        let t0 = std::time::Instant::now();
        let got = crate::android::player_for(pcm)?;
        // 切歌加速的量測：換音源含轉成輸出的取樣率
        crate::say!(
            "播放器：{}（{} ms；轉取樣率 {:?}）",
            if got.1 {
                "沿用輸出流換歌"
            } else {
                "開新的輸出流"
            },
            t0.elapsed().as_millis(),
            got.0.resampled_from()
        );
        got
    };
    #[cfg(not(target_os = "android"))]
    let player = Rc::new(Player::open_default(pcm, Duration::from_secs(10))?);
    let tb = player.time_base();
    let now = move || tb.now_ns() as f64 / 1e6;

    // 畫面、渲染端、Presenter
    #[cfg(not(target_os = "android"))]
    if overlay {
        crate::overlay_window_next();
    }
    let ui = LyricsView::new()?;
    crate::use_for_tr(&ui);
    crate::text_menu::wire_window!(&ui);
    {
        use crate::touch_down::Turn;
        let w = ui.as_weak();
        // 打點頁沒有兩指的手勢
        crate::touch_down::wire(
            ui.window(),
            &ui.global::<crate::Kit>(),
            "lyrics",
            move || match w.upgrade() {
                Some(u) if u.get_tap_mode() => Turn::Last {
                    gesture: (0.0, 0.0),
                    button: u.global::<crate::Kit>().get_on_button(),
                },
                Some(_) => Turn::Both,
                None => Turn::Away,
            },
        );
    }
    crate::say!("介面語言：{}", crate::select_language(layer.as_ref()));
    ui.set_window_title(
        karastella_core::brand::title(
            karastella_core::brand::App::Lyrics,
            crate::codes::language(),
        )
        .into(),
    );
    let timing = Rc::new(Cell::new(Timing::default()));
    let mut host = SlintHost::new(&ui, timing.clone());
    host.restyle(look);
    {
        use karastella_core::fontrun::Font;
        let first = |f: Font| host.fonts.families(f).first().cloned().unwrap_or_default();
        crate::say!(
            "字型：日文「{}」、繁中「{}」、簡中「{}」、韓文「{}」、拉丁「{}」（空＝系統預設）",
            first(Font::Ja),
            first(Font::ZhHant),
            first(Font::ZhHans),
            first(Font::Ko),
            first(Font::Latin)
        );
    }
    let presenter = Rc::new(RefCell::new(Presenter::new(
        host,
        Follower::new(),
        Box::new(now),
    )));
    {
        let mut p = presenter.borrow_mut();
        p.set_display(Some(LyricsTimeline(display)));
        p.set_offset(app_offset);
        let t = now();
        let s = p.follower.track(t);
        p.apply(Some(s));
        // Android：輸出流剛開始的 0.2～0.4 秒，裝置還沒真的出聲、位置卻照常往前推，之後才一段一段拉回來
        // （合計約 0.1～0.2 秒）。照真正的 App 的做法：輸出流先空轉一下再播（見下面的 warm）
        #[cfg(not(target_os = "android"))]
        {
            let s = p
                .follower
                .set_state(karastella_view::follow::State::Play, t);
            p.apply(s);
        }
        #[cfg(target_os = "android")]
        let _ = t;
    }
    let t_lyric = timing.clone();
    ui.on_lyric_time(move |_| t_lyric.get().at(now()) as f32);

    // App 內建歌詞的時間微調列（ui/lyrics.slint 的 app-nudge）：和浮動歌詞同一套（nudge.rs）；
    // 記住這首記在這首記住的設定（依音檔，和浮動歌詞、電腦版同一筆 nudge_ms）
    let app_song = karastella_core::discovery::Song {
        path: audio.clone(),
        subsong: None,
        artist: None,
        title: None,
    };
    let app_cfg = config_dir.and_then(|d| karastella_core::sandbox::ConfigDir::open(d, false).ok());
    let remembered = app_cfg
        .as_ref()
        .and_then(|cd| crate::songlyrics::song_record(cd, &app_song))
        .and_then(|r| r.get("nudge_ms").and_then(serde_json::Value::as_i64));
    // 同一首重新開始（單曲重複、重播）：沿用上一輪的微調（PV-480）；換了歌才照記住的或歸零
    let start_adjust = APP_NUDGE
        .with(|l| l.borrow().clone())
        .filter(|(p, _)| audio.is_some() && *p == audio)
        .map_or(remembered.unwrap_or(0), |(_, v)| v);
    APP_NUDGE.with(|l| *l.borrow_mut() = Some((audio.clone(), start_adjust)));
    // （本首微調, 記住這首？, 那一組的狀態）
    let app_nudge = Rc::new(RefCell::new((
        start_adjust,
        remembered.is_some(),
        crate::nudge::Nudge::default(),
    )));
    let global_base = app_offset as i64;
    let global_base = Rc::new(Cell::new(global_base));
    if start_adjust != 0 {
        presenter
            .borrow_mut()
            .set_offset((global_base.get() + start_adjust) as f64);
    }
    {
        let (st, pr, base) = (app_nudge.clone(), presenter.clone(), global_base.clone());
        let config_path = config.clone();
        ui.on_app_nudge(move |a| {
            use crate::nudge::{FINE_MS, STEP_MS};
            let n = now();
            let mut g = st.borrow_mut();
            let (adjust, remembered, nd) = &mut *g;
            let before = *adjust;
            match a.as_str() {
                "minus" => *adjust -= STEP_MS,
                "plus" => *adjust += STEP_MS,
                "minus10" => *adjust -= FINE_MS,
                "plus10" => *adjust += FINE_MS,
                "reset" => *adjust = 0,
                "close" => {
                    nd.reset();
                    crate::say!("時間微調列：收起");
                }
                "open" => crate::say!("時間微調列：打開（長按歌詞區）"),
                "align" => {
                    if nd.aligning {
                        nd.aligning = false;
                        let r = pr.borrow().align_now().map(|t| t - base.get());
                        if let Ok(v) = r {
                            *adjust = v;
                        }
                        nd.toast(crate::nudge::align_text(r), n);
                        crate::say!("時間微調：對齊 {r:?}");
                    } else {
                        nd.arm();
                    }
                }
                "remember" => {
                    if let Some(cd) = &app_cfg {
                        let on = !*remembered;
                        if crate::songlyrics::write_song_nudge(cd, &app_song, on.then_some(*adjust))
                        {
                            *remembered = on;
                            nd.toast(crate::nudge::remember_text(on, *adjust), n);
                        }
                    }
                }
                "global" if *adjust != 0 => {
                    // 加到全域偏移：寫設定檔的 [overlay] offset_ms（全域＋微調）、微調歸零；這首不再另外記
                    // 設定檔現在的全域偏移（這首開始之後可能改過）＋微調
                    let glob = config_path
                        .as_deref()
                        .and_then(|c| {
                            karastella_core::sandbox::read_any(
                                std::path::Path::new(c),
                                CONFIG_MAX_BYTES,
                            )
                            .ok()
                        })
                        .map(|b| parse_config(&b))
                        .map_or(0, |l| {
                            karastella_view::shown::total_offset(Some(&l), None, 0)
                        })
                        + *adjust;
                    if let Some(cd) = &app_cfg {
                        let ch = karastella_core::settings::edit::Change::set(
                            &["overlay", "offset_ms"],
                            karastella_core::settings::Value::Int(glob),
                        );
                        if let Err(e) = karastella_core::settings::store::save(cd, &[ch]) {
                            crate::say!("時間微調：全域偏移存不了（{e:?}）");
                        }
                        if *remembered {
                            crate::songlyrics::write_song_nudge(cd, &app_song, None);
                        }
                    }
                    *remembered = false;
                    base.set(base.get() + *adjust);
                    *adjust = 0;
                    nd.toast(crate::nudge::global_text(glob), n);
                }
                _ => {}
            }
            if *adjust != before || a == "global" {
                pr.borrow_mut().set_offset((base.get() + *adjust) as f64);
            }
            if *adjust != before {
                APP_NUDGE.with(|l| *l.borrow_mut() = Some((app_song.path.clone(), *adjust)));
                if *remembered && let Some(cd) = &app_cfg {
                    crate::songlyrics::write_song_nudge(cd, &app_song, Some(*adjust));
                }
                if a != "align" {
                    nd.toast(crate::nudge::changed_text(*adjust, base.get()), n);
                }
                crate::say!("時間微調：本首 {:+} ms", *adjust);
            }
        });
    }
    // 那一組的字與提示（每 0.1 秒；提示到時收起）
    let nudge_timer = slint::Timer::default();
    {
        let (st, w) = (app_nudge.clone(), ui.as_weak());
        nudge_timer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(100),
            move || {
                if let Some(ui) = w.upgrade() {
                    let mut g = st.borrow_mut();
                    let (adjust, remembered, nd) = &mut *g;
                    nd.show(&ui, *adjust, *remembered, now());
                }
            },
        );
    }

    // 打點畫面（接線在 src/tap_screen.rs）
    let tap = crate::tap_screen::wire(crate::tap_screen::Context {
        ui: &ui,
        player: &player,
        presenter: &presenter,
        now,
        source: tap_source.clone(),
        rebuild: Box::new(rebuild),
        calib_layer: calib_layer.clone(),
        calib_config: calib_config.clone(),
        end_ms,
    });
    // 只開歌詞檔、沒有音檔：標題寫那個檔的名稱（沒有的話寫「範例」，像是開錯了）
    #[cfg(feature = "app-next")]
    if let (Some(p), None) = (&path, &audio) {
        crate::player_ui::title_of(&ui, std::path::Path::new(p));
    }
    let (tap_on, tapper, calib_ns, looping, wrapped_at) = (
        tap.tap_on.clone(),
        tap.tapper.clone(),
        tap.calib_ns.clone(),
        tap.looping.clone(),
        tap.wrapped_at.clone(),
    );
    let (do_stamp, toggle_play, enter_tap, leave_tap) = (
        tap.do_stamp.clone(),
        tap.toggle_play.clone(),
        tap.enter_tap.clone(),
        tap.leave_tap.clone(),
    );
    let (save_tap, tap_do, toggle_loop, set_speed) = (
        tap.save_tap.clone(),
        tap.tap_do.clone(),
        tap.toggle_loop.clone(),
        tap.set_speed.clone(),
    );

    // 按鍵：空白鍵暫停／繼續、← → 往前／往後跳 5 秒（桌面歌詞模式滑鼠穿透、拿不到按鍵，只在視窗模式有用）；
    // 打點畫面另外有 F／J、Ctrl+←／→、↑／↓、1～4、Ctrl+Z／Y／S、Esc（tap-flow §1.2）
    {
        let (p4, pl4) = (presenter.clone(), player.clone());
        let left: slint::SharedString = slint::platform::Key::LeftArrow.into();
        let right: slint::SharedString = slint::platform::Key::RightArrow.into();
        let up: slint::SharedString = slint::platform::Key::UpArrow.into();
        let down: slint::SharedString = slint::platform::Key::DownArrow.into();
        let esc: slint::SharedString = slint::platform::Key::Escape.into();
        // Android 的「返回」：打點畫面時回到顯示（沒處理的話 Slint 會關掉 App）
        let back: slint::SharedString = slint::platform::Key::Back.into();
        let (on4, st4, tg4, td4, sv4, lv4) = (
            tap_on.clone(),
            do_stamp.clone(),
            toggle_play.clone(),
            tap_do.clone(),
            save_tap.clone(),
            leave_tap.clone(),
        );
        let lp4 = toggle_loop.clone();
        let ss4 = set_speed.clone();
        // 遊戲手把（quick-tap.md §3；PAD-1 B、 PAD-2 A）：要套上修改的 Slint Android 後端（android/slint-backend）才收得到
        let pad = std::rc::Rc::new(std::cell::RefCell::new(
            crate::quick_tap::PadInput::default(),
        ));
        let pad_t0 = std::time::Instant::now();
        #[cfg(target_os = "android")]
        let w_back = ui.as_weak();
        // 播放器的焦點（電視遙控器與鍵盤；design/player §6）：打點畫面以外、不是手把轉來的鍵先問它
        let focus = std::rc::Rc::new(std::cell::RefCell::new((
            crate::player_focus::resume(&ui),
            crate::player_focus::OkPress::default(),
        )));
        {
            let (w, f, on) = (ui.as_weak(), focus.clone(), on4.clone());
            ui.on_key_up(move |text| {
                let Some(u) = w.upgrade() else { return false };
                if on.get() {
                    return false;
                }
                let (fo, ok) = &mut *f.borrow_mut();
                crate::player_focus::handle(&u, fo, ok, &text, false, true)
            });
        }
        {
            // 彈出選單開著時，按鍵送到彈出視窗：轉交給下面同一套處理（返回鍵關選單、上下選項）
            let g = ui.global::<crate::Player>();
            let w = ui.as_weak();
            g.on_popup_key(move |t, c, r| w.upgrade().is_some_and(|u| u.invoke_key(t, c, r)));
            let w = ui.as_weak();
            g.on_popup_key_up(move |t| w.upgrade().is_some_and(|u| u.invoke_key_up(t)));
        }
        let w_focus = ui.as_weak();
        ui.on_key(move |text, ctrl, repeat| {
            // 按住「返回」不放：只算第一下，後面自動重複的收下、不再關一層（最上層會當成連按兩次、退到背景）
            if repeat && text == back {
                return true;
            }
            if !on4.get()
                && crate::quick_tap::pad_of_text(&text).is_none()
                && let Some(u) = w_focus.upgrade()
            {
                let (fo, ok) = &mut *focus.borrow_mut();
                if crate::player_focus::handle(&u, fo, ok, &text, repeat, false) {
                    return true;
                }
            }
            // 倒退、前進（毫秒）
            let mut jump: Option<f64> = None;
            if let Some(p) = crate::quick_tap::pad_of_text(&text) {
                use crate::quick_tap::Action as A;
                use crate::tapping::Tapper;
                use karastella_core::edit::session::TapMove;
                let ms = i64::try_from(pad_t0.elapsed().as_millis()).unwrap_or(i64::MAX);
                // 按住不放的自動重複＝時間往前走（只有「結束」要長按；其他動作按下就發、重複不再發）
                let act = crate::quick_tap::press(&mut pad.borrow_mut(), p, repeat, ms);
                let tapping = on4.get();
                let step = |m: TapMove| move |t: &mut Tapper| t.step(m);
                match act {
                    None => return true,
                    Some(A::Stamp) if tapping => st4(),
                    Some(A::Undo) if tapping => td4(&|t| t.undo()),
                    Some(A::PrevLine) if tapping => td4(&step(TapMove::PrevLine)),
                    Some(A::NextLine) if tapping => td4(&step(TapMove::NextLine)),
                    Some(A::StepBack) if tapping => td4(&step(TapMove::Prev)),
                    Some(A::StepForward) if tapping => td4(&step(TapMove::Next)),
                    Some(A::LoopLine) if tapping => lp4(),
                    Some(A::CycleTarget) if tapping => td4(&|t| t.cycle_target()),
                    Some(A::SpeedDown) if tapping => ss4(-1),
                    Some(A::SpeedUp) if tapping => ss4(1),
                    Some(A::Exit) if tapping => lv4(),
                    Some(A::PlayPause) => tg4(),
                    Some(A::SeekBack) => jump = Some(-5_000.0),
                    Some(A::SeekForward) => jump = Some(5_000.0),
                    Some(_) => {}
                }
                if jump.is_none() {
                    return true;
                }
            }
            // 「,」「.」：倒退、前進（按鈕、左右滑也走這裡；打點中 ←、→ 是移一站，不能借）
            if !ctrl && (text == "," || text == ".") {
                jump = Some(if text == "," { -5_000.0 } else { 5_000.0 });
            }
            if on4.get() && jump.is_none() {
                // 打點鍵：第一個動作就蓋（tech-stack §2）
                if !ctrl && (text == "f" || text == "j" || text == "F" || text == "J") {
                    // 按住不放只算一次：連發的每一下都算的話，後面的字會一路被蓋上時間
                    if !repeat {
                        st4();
                    }
                    return true;
                }
                use crate::tapping::Tapper;
                use karastella_core::edit::session::TapMove;
                // ←、→ 移一站（studio-ui §4.4）
                let act: Option<&dyn Fn(&mut Tapper) -> String> = if text == left {
                    Some(&|t| t.step(TapMove::Prev))
                } else if text == right {
                    Some(&|t| t.step(TapMove::Next))
                } else if text == up {
                    Some(&|t| t.step(TapMove::PrevLine))
                } else if text == down {
                    Some(&|t| t.step(TapMove::NextLine))
                } else if ctrl && (text == "z" || text == "\u{1a}") {
                    Some(&|t| t.undo())
                } else if ctrl && (text == "y" || text == "\u{19}") {
                    Some(&|t| t.redo())
                } else if !ctrl && matches!(text.as_str(), "1" | "2" | "3" | "4") {
                    let k = text.as_str().parse::<usize>().unwrap_or(2) - 1;
                    td4(&move |t| t.set_target(k));
                    return true;
                } else {
                    None
                };
                if let Some(a) = act {
                    td4(a);
                    return true;
                }
                if ctrl && (text == "s" || text == "\u{13}") {
                    sv4();
                    return true;
                }
                if !ctrl && (text == "l" || text == "L") {
                    lp4();
                    return true;
                }
                if !ctrl && (text == "-" || text == "=") {
                    ss4(if text == "-" { -1 } else { 1 });
                    return true;
                }
                if text == esc || text == back {
                    lv4();
                    return true;
                }
            }
            // Android 的「返回」（打點、設定頁以外）：回上一頁；最上層連按兩次退到背景（PV-414）
            #[cfg(target_os = "android")]
            if text == back {
                return w_back
                    .upgrade()
                    .is_some_and(|u| crate::android::on_back(&u));
            }
            if text == " " {
                tg4();
                return true;
            }
            let t = now();
            let mut p = p4.borrow_mut();
            let step = if let Some(j) = jump {
                j
            } else if text == left {
                -5_000.0
            } else if text == right {
                5_000.0
            } else {
                // Android：記下沒作用的按鍵（看實體鍵盤的按下有沒有被輸入法接走）
                // （Shift、Ctrl、Alt 這些修飾鍵本身不記）
                #[cfg(target_os = "android")]
                if !text.chars().all(|c| ('\u{10}'..='\u{17}').contains(&c)) {
                    crate::say!("按鍵 {:?}（示範裡沒有作用）", text);
                }
                return false;
            };
            let cur = pl4
                .position()
                .map_or(0.0, |pos| pl4.clock().frame_to_ms(pos.frame));
            let to = (cur + step).clamp(0.0, f64::from(end_ms));
            let frame = (to * f64::from(pl4.sample_rate()) / 1000.0) as u64;
            pl4.send(Command::Seek(frame));
            let s = p.follower.seek(to, t);
            p.apply(Some(s));
            crate::say!("跳到 {:.1} 秒", to / 1000.0);
            true
        });
    }

    // 平板的觸控（PV-145）：點一下＝空白鍵、左右滑＝← →（和鍵盤同一套）；接線在 android.rs
    #[cfg(target_os = "android")]
    crate::android::wire_touch(&ui);

    // 換歌（Android）：長按叫出系統的選檔畫面，選好的檔放進 next、結束這一輪（暫定，PV-146；接線在 android.rs）
    let next: Rc<RefCell<Option<Vec<std::path::PathBuf>>>> = Rc::default();
    #[cfg(target_os = "android")]
    let _picker = crate::android::wire_picker(&ui, next.clone());

    // 每一格：記間隔與對時誤差、到了就換頁
    let stats = Rc::new(RefCell::new((
        Vec::<f64>::new(),
        Vec::<f64>::new(),
        None::<f64>,
        now(),
    )));
    // 時鐘的穩定度：播放中「播放器的位置－牆鐘」應該是常數；記開頭第一個值與每秒的值，看有沒有跳
    let drift = Rc::new(RefCell::new((
        None::<f64>,
        Vec::<f64>::new(),
        None::<f64>,
        None::<f64>,
    )));
    let dr3 = drift.clone();
    let (p2, pl2, st2, tm2) = (
        presenter.clone(),
        player.clone(),
        stats.clone(),
        timing.clone(),
    );
    ui.on_frame(move || {
        let n = now();
        let mut st = st2.borrow_mut();
        if let Some(prev) = st.2 {
            st.0.push(n - prev);
        }
        st.2 = Some(n);
        if let Some(pos) = pl2.position().filter(|p| p.playing) {
            let actual = pl2.clock().frame_to_ms(pos.frame);
            st.1.push((tm2.get().at(n) - actual).abs());
        }
        drop(st);
        let mut p = p2.borrow_mut();
        if p.host.switch_if_due(n) {
            p.page_switched();
        }
    });

    // 播放器的位置：每 15 ms 一則（照外掛的做法）；每秒印一次統計；播完結束
    #[cfg(not(target_os = "android"))]
    player.send(Command::Play);
    // Android：輸出流先空轉一下再播（android.rs）
    #[cfg(target_os = "android")]
    let _warm = crate::android::start_warm(presenter.clone(), player.clone(), now, reused);
    let feed = Rc::new(slint::Timer::default());
    let (tap_on3, clock_tenth) = (tap_on.clone(), Cell::new(-1i64));
    let (lp3, wa3, tp3, cn3, last_ms3) = (
        looping.clone(),
        wrapped_at.clone(),
        tapper.clone(),
        calib_ns.clone(),
        Cell::new(0.0f64),
    );
    let (p3, pl3, st3, weak) = (
        presenter.clone(),
        player.clone(),
        stats.clone(),
        ui.as_weak(),
    );
    // 設定檔改了就即時套用（和 Qt 版一樣）：每秒看一次內容有沒有變，變了重算外觀與顯示時間軸、照目前的位置重畫
    let watch = slint::Timer::default();
    if let Some(c) = config {
        let (p5, doc5) = (presenter.clone(), doc.clone());
        let (nudge5, base5) = (app_nudge.clone(), global_base.clone());
        let mut last = config_bytes.unwrap_or_default();
        #[cfg(target_os = "android")]
        let mut skin_overlay = skin_overlay;
        // Android 新版：設定畫面開著時照「設定檔 ⊕ 草稿」，草稿變了馬上重看（每 0.2 秒看記號，設定檔照舊每秒看一次）
        #[cfg(all(target_os = "android", feature = "app-next"))]
        let mut tick = 0u32;
        let every = if cfg!(all(target_os = "android", feature = "app-next")) {
            Duration::from_millis(200)
        } else {
            Duration::from_secs(1)
        };
        watch.start(slint::TimerMode::Repeated, every, move || {
            #[cfg(all(target_os = "android", feature = "app-next"))]
            let bytes = {
                tick = tick.wrapping_add(1);
                let kick = crate::settings_ui::host::take_kick();
                if !kick && tick % 5 != 0 {
                    return;
                }
                match crate::settings_ui::host::draft() {
                    Some(b) => b,
                    None => match karastella_core::sandbox::read_any(
                        std::path::Path::new(&c),
                        CONFIG_MAX_BYTES,
                    ) {
                        Ok(b) => b,
                        Err(_) => return,
                    },
                }
            };
            #[cfg(not(all(target_os = "android", feature = "app-next")))]
            let Ok(bytes) =
                karastella_core::sandbox::read_any(std::path::Path::new(&c), CONFIG_MAX_BYTES)
            else {
                return;
            };
            #[cfg(target_os = "android")]
            let same = {
                let now = crate::intent::system_contrast();
                now == crate::SYSTEM_CONTRAST.swap(now, std::sync::atomic::Ordering::Relaxed)
            };
            #[cfg(not(target_os = "android"))]
            let same = true;
            if same && bytes == last {
                return;
            }
            last = bytes;
            let layer = parse_config(&last);
            #[cfg(target_os = "android")]
            if !skin_fixed {
                let id = crate::skin_id_of(Some(&layer));
                if id != skin_id {
                    skin_overlay = skin_home
                        .as_deref()
                        .and_then(|d| crate::android::skin_overlay(d, Some(&layer)));
                    skin_id = id;
                }
            }
            let layer = match &skin_overlay {
                Some(o) => crate::skinned(Some(&layer), o),
                None => layer,
            };
            let shown = Shown::from_settings(Some(&layer));
            let hints = hint_texts(shown.hint, &shown.hint_text, "", "", &|s: &str| {
                crate::tc("InterludeHint", "", s)
            });
            let opts = shown.options(&doc5, duration_ms, song_cjk, song_gap, hints, marks.clone());
            let mut p = p5.borrow_mut();
            p.host.restyle(crate::look_for(Some(&layer)));
            p.set_display(Some(LyricsTimeline(Display::build(&doc5, &opts))));
            // 偏移也照新的設定（設定畫面開著時照草稿，改了馬上看得到）；這首的時間微調照樣加上
            let base = total_offset(Some(&layer), Some(APP_PLAYER), 0);
            base5.set(base);
            p.set_offset((base + nudge5.borrow().0) as f64);
            p.refresh();
            crate::say!("設定檔改了：已套用");
        });
    }
    #[cfg(target_os = "android")]
    let feed_again = Rc::downgrade(&feed);
    feed.start(slint::TimerMode::Repeated, FEED, move || {
        // App 看不到的時候不必對得那麼密（在背景一直醒來很耗電）：播放中 0.1 秒、停著 0.25 秒一次；看得到就恢復
        #[cfg(target_os = "android")]
        if let Some(t) = feed_again.upgrade() {
            let every = match (
                crate::android::VISIBLE.load(std::sync::atomic::Ordering::Relaxed),
                pl3.position().is_some_and(|p| p.playing),
            ) {
                (true, _) => FEED,
                (false, true) => Duration::from_millis(100),
                (false, false) => Duration::from_millis(250),
            };
            if t.interval() != every {
                t.set_interval(every);
            }
        }
        let n = now();
        let mut p = p3.borrow_mut();
        if let Some(pos) = pl3.position() {
            let ms = pl3.clock().frame_to_ms(pos.frame);
            if pos.playing {
                let mut d = dr3.borrow_mut();
                let off = ms - n;
                // 跳動的那一刻（和上一則差超過 2 ms）記下來：播放後第幾毫秒、跳了多少
                if let Some(prev) = d.3.filter(|prev| (off - prev).abs() > 2.0) {
                    crate::say!(
                        "時鐘跳動：播放後 {:.0} ms、位置 {:.0} ms、跳 {:+.2} ms",
                        n - d.2.unwrap_or(n),
                        ms,
                        off - prev
                    );
                }
                d.2.get_or_insert(n);
                d.3 = Some(off);
                d.0.get_or_insert(off);
                d.1.push(off);
            }
            let s = p.follower.position_rate(ms, n, n, Some(pos.rate));
            p.apply(s);
            // Android：播完不關 App，停在結尾（點一下從頭播；暫定 PV-300）。桌面的示範照舊播完結束
            if ms >= f64::from(end_ms) - 50.0 && !tap_on3.get() && !cfg!(target_os = "android") {
                let _ = slint::quit_event_loop();
            }
            // 循環繞回（位置往回跳）：記下時刻；過了寬限時間游標回到那一行的第一站
            if let Some((line, start)) = lp3.get() {
                if pos.playing && ms + 100.0 < last_ms3.get() {
                    wa3.set(Some(n));
                }
                let grace = 300.0 + cn3.get().unsigned_abs() as f64 / 1e6;
                if wa3.get().is_some_and(|w| n - w >= grace) {
                    wa3.set(None);
                    let mut g = tp3.borrow_mut();
                    if let Some(t) = g.as_mut()
                        && t.rewind_line(line, start)
                        && let Some(u) = weak.upgrade()
                    {
                        crate::tap_screen::tap_lines(&u, t);
                    }
                }
            }
            last_ms3.set(ms);
            // 打點畫面的位置（換到下一個 0.1 秒才更新）
            if tap_on3.get() {
                let tenth = (ms / 100.0) as i64;
                if tenth != clock_tenth.get() {
                    clock_tenth.set(tenth);
                    if let Some(u) = weak.upgrade() {
                        u.set_tap_clock(
                            crate::tapping::clock_text(tenth * 100, i64::from(end_ms)).into(),
                        );
                    }
                }
            }
        }
        let s = p.follower.tick(n);
        p.apply(s);
        // 缺字的提示（每種文字一次）
        for (code, list) in p.host.glyph_missing.drain(..) {
            crate::say!("缺字：{code} 的字型清單 {list:?} 都沒有這一頁的某些字（交給系統的備援字型）");
        }
        let mut st = st3.borrow_mut();
        if n - st.3 >= 1000.0 && !st.0.is_empty() {
            let mut f = std::mem::take(&mut st.0);
            let mut e = std::mem::take(&mut st.1);
            crate::say!(
                "畫面間隔：{} 格、中位數 {:.2} ms、第 95 百分位 {:.2} ms、最大 {:.2} ms｜對時誤差（畫面－播放器）：中位數 {:.1} ms、第 95 百分位 {:.1} ms｜對時 {} 次、換頁 {} 次",
                f.len(),
                percentile(&mut f, 0.5),
                percentile(&mut f, 0.95),
                f.iter().copied().fold(0.0, f64::max),
                percentile(&mut e, 0.5),
                percentile(&mut e, 0.95),
                p.syncs,
                p.host.switches
            );
            let mut d = dr3.borrow_mut();
            if let Some(first) = d.0 {
                let mut v: Vec<f64> = d.1.drain(..).map(|x| x - first).collect();
                if !v.is_empty() {
                    let lo = v.iter().copied().fold(f64::INFINITY, f64::min);
                    let hi = v.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                    crate::say!(
                        "時鐘（播放器的位置－牆鐘，和開頭比）：中位數 {:+.2} ms、範圍 {:+.2}～{:+.2} ms",
                        percentile(&mut v, 0.5),
                        lo,
                        hi
                    );
                }
            }
            st.3 = n;
        }
        let _ = &weak;
    });

    // 版面（[overlay.layout]）：行距與排法；桌面歌詞模式照錨點、邊距、最大寬度擺視窗、高度跟著內容
    let layout = karastella_view::place::Layout::from_layer(layer.as_ref());
    crate::apply_layout(&ui, &layout);
    #[cfg(windows)]
    let _fit = overlay.then(|| {
        crate::keep_fitted(
            &ui,
            Rc::new(RefCell::new((layout, crate::main_font_px(layer.as_ref())))),
            Rc::default(),
            None,
        )
    });
    // 一開就進打點畫面（桌面開發的 --tap）
    if tap_at_start {
        enter_tap();
    }
    // 測試用的模擬操作（--simulate-tap）
    let mut _sim = Vec::new();
    for (action, ms) in simulate_tap {
        let timer = slint::Timer::default();
        let (st, sv, en, lv, td, uw, tg) = (
            do_stamp.clone(),
            save_tap.clone(),
            enter_tap.clone(),
            leave_tap.clone(),
            tap_do.clone(),
            ui.as_weak(),
            toggle_play.clone(),
        );
        timer.start(
            slint::TimerMode::SingleShot,
            Duration::from_millis(ms),
            move || match action.as_str() {
                "press" => st(),
                "play" => tg(),
                "save" => sv(),
                "tap" => en(),
                "back" => lv(),
                "slower" => {
                    if let Some(u) = uw.upgrade() {
                        u.invoke_key("-".into(), false, false);
                    }
                }
                "loop" => {
                    if let Some(u) = uw.upgrade() {
                        u.invoke_tap_toggle_loop();
                    }
                }
                "calibrate" => {
                    if let Some(u) = uw.upgrade() {
                        u.invoke_tap_calibrate();
                    }
                }
                "undo" => td(&|t| t.undo()),
                "redo" => td(&|t| t.redo()),
                "quit" => {
                    let _ = slint::quit_event_loop();
                }
                a if a.starts_with("target") => {
                    let k = a[6..].parse::<usize>().unwrap_or(1);
                    td(&move |t| t.set_target(k));
                }
                a => crate::say!("模擬：不認得的動作 {a}"),
            },
        );
        _sim.push(timer);
    }
    // 桌面歌詞模式。Slint 在事件迴圈開始後才建立 winit 的視窗：滑鼠穿透等迴圈起來再設
    ui.set_overlay(overlay);
    ui.show()?;
    // Android：播放器是單一視窗上最底下那一層，Studio 與對話框疊在上面（design/tablet-adaptation §9 A-3）
    crate::window_stack::remember_base();
    #[cfg(not(target_os = "android"))]
    if overlay {
        crate::set_click_through(&ui, true, |r| match r {
            Ok(()) => crate::say!("滑鼠穿透：已設"),
            Err(e) => crate::say!("滑鼠穿透：沒設成（{e}）"),
        });
    }
    slint::run_event_loop()?;
    crate::player_focus::leave(&ui);
    // 打點打到一半被換歌、重建畫面打斷：先自動存，下次打開打點畫面接著做
    tap.save_progress();
    let picked = next.borrow_mut().take();
    // 換歌（下一輪重建畫面）：清單的開合、側欄分頁、開著的設定畫面記下來，下一輪照著還原（player_ui::park）
    #[cfg(feature = "app-next")]
    if picked.is_some() && ui.global::<crate::Player>().get_on() {
        crate::player_ui::park(&ui);
    }
    // 換歌時不藏視窗（下一輪沿用同一個視窗）：藏起最後一個視窗時 Slint 會再排一個「結束事件迴圈」，
    // 事件迴圈已經結束了，那一個會留到下一輪、一開始就把它結束（Android 平板實測）
    if picked.is_none() {
        ui.hide()?;
    }
    Ok(picked.map_or(Next::Done, Next::Open))
}

#[cfg(test)]
mod tests {
    /// 只有歌詞檔：只有行時間的也照每一行的時間放完，不是兩秒就停；很後面的時間也放得到。
    #[test]
    fn lyrics_without_audio_last_as_long_as_their_lines() {
        let of = |s: &str| {
            let d = super::lyrics_doc(s.as_bytes(), "lrc", false, None, None);
            let b = super::beeps(&d.unwrap().0);
            (b.at_ms, b.length_ms)
        };
        assert_eq!(
            of("[00:01.00]a\n[00:08.00]b\n"),
            (vec![1_000, 8_000], 10_000)
        );
        let (starts, end) = of("[00:01.00]<00:01.00>a<00:02.00>b<00:03.00>\n");
        assert_eq!(starts, [1_000, 2_000]);
        assert_eq!(end, 5_000);
        assert_eq!(of("[99:00.00]a\n").1, 99 * 60_000 + 2_000);
    }

    #[test]
    fn missing_lyrics_make_an_empty_document_only_when_asked() {
        let d = super::lyrics_doc(b"", "lrc", true, None, None).unwrap().0;
        assert!(d.main_track().is_some_and(|t| t.lines.is_empty()));
        assert!(
            super::lyrics_doc(b"", "lrc", false, None, None).is_err(),
            "沒說找不到時，空的位元組照舊是錯"
        );
        let d = super::lyrics_doc(b"[00:01.00]a\n", "lrc", false, None, None)
            .unwrap()
            .0;
        assert_eq!(d.main_track().map(|t| t.lines.len()), Some(1));
        // 雙行寫法（同一時間的下一行是假名行）：讀完照設定自動分軌，假名行認成讀音——讀音顯示是ルビ時才畫得成ルビ
        // （否則沒變成ルビ）。樣本用自動分軌的合成樣本（tests/fixtures/recognize，不是歌詞）
        let dual = include_bytes!("../../../tests/fixtures/recognize/a2/001-dual-shared.lrc");
        let plain = super::lyrics_doc(b"[00:01.00]a\n", "lrc", false, None, None)
            .unwrap()
            .0;
        assert!(plain.main_track().is_some());
        let d = super::lyrics_doc(dual, "lrc", false, None, None).unwrap().0;
        let main = d.main_track().unwrap();
        assert!(
            main.lines
                .iter()
                .any(|l| l.words.iter().any(|w| !w.readings.is_empty())),
            "假名行收成讀音（沒有辨識時一個讀音都沒有）"
        );
    }

    use super::pick_from_names;

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn picks_the_first_audio_by_name_and_sees_the_config() {
        let (a, c) = pick_from_names(&names(&[
            "b.FLAC",
            "a.mp3",
            "a.lrc",
            "karastella.toml",
            "x.txt",
        ]));
        assert_eq!(a.as_deref(), Some("a.mp3"));
        assert!(c);
    }

    #[test]
    fn received_names_are_made_safe() {
        use super::{fallback_name, safe_name};
        assert_eq!(safe_name("歌.mp3", 0), "歌.mp3");
        assert_eq!(safe_name("a:b?.lrc", 1), "a_b_.lrc");
        assert_eq!(safe_name("con", 2), "file2");
        assert_eq!(safe_name("x. ", 3), "x");
        assert_eq!(
            fallback_name("content://media/external/audio/media/42", 0),
            "42"
        );
        assert_eq!(fallback_name("content://x/", 5), "file5");
    }

    #[test]
    fn nothing_to_play_without_audio() {
        let (a, c) = pick_from_names(&names(&["a.lrc", "notes.txt"]));
        assert_eq!(a, None);
        assert!(!c);
    }
}
