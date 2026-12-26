//! 把 Rust 版的畫面畫成圖（`cargo xtask ui-shots`）：用 Slint 的軟體繪製器畫進記憶體、存成 PNG，
//! 不開視窗、不碰螢幕。輸出在 `target/ui-shots/`（每一張一個 PNG＋一頁 `index.html` 並排看）。
//!
//! - 桌面歌詞設定的每一頁 × 三種介面語言 × 兩種視窗大小；控制面板；桌面歌詞的樣本列（量字、掃光、振假名的陰影）。
//! - 寫檔一律經核心的沙箱（工作目錄＝目前的資料夾，輸出要在它底下）。
//! - 設定資料夾用輸出資料夾裡自己建的（`config-<語言>/karastella.toml`），不讀、不寫使用者的設定。
//! - 自動檢查：唱完的那一張不能留未唱顏色的像素（右緣沒掃到）。不過的印出來，程式結束碼非 0。
//! - 一個行程只能設一次 Slint 的平台：全部在同一個行程、同一個繪製視窗輪流畫（畫完一個收起來再畫下一個）。

use std::cell::{Cell, RefCell};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use slint::ComponentHandle;
use slint::platform::software_renderer::{
    MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType,
};
use slint::platform::{Platform, WindowAdapter};

thread_local! {
    static CLOCK: Cell<Duration> = const { Cell::new(Duration::ZERO) };
}

struct ShotPlatform {
    window: Rc<MinimalSoftwareWindow>,
}

impl Platform for ShotPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.window.clone())
    }
    fn duration_since_start(&self) -> Duration {
        CLOCK.with(Cell::get)
    }
}

/// 畫一格（時鐘往前推一點、跑變更處理，再畫兩次讓版面穩定）。`bg`：透明的地方墊什麼顏色（桌面歌詞的透明背景）。
/// 電視樣稿：`inner` 大小的畫面放進 `outer` 的中間，四周填背景色，留邊的界線畫灰色虛線（design/player §6.4）。
fn framed(rgb: &[u8], inner: (u32, u32), outer: (u32, u32), bg: [u8; 3]) -> Vec<u8> {
    let (iw, ih) = (inner.0 as usize, inner.1 as usize);
    let (ow, oh) = (outer.0 as usize, outer.1 as usize);
    let (ox, oy) = ((ow - iw) / 2, (oh - ih) / 2);
    let mut out: Vec<u8> = std::iter::repeat_n(bg, ow * oh).flatten().collect();
    for y in 0..ih {
        let src = &rgb[y * iw * 3..(y + 1) * iw * 3];
        let at = ((y + oy) * ow + ox) * 3;
        out[at..at + iw * 3].copy_from_slice(src);
    }
    let mut dot = |x: usize, y: usize| {
        if ((x + y) / 4).is_multiple_of(2) {
            let at = (y * ow + x) * 3;
            out[at..at + 3].copy_from_slice(&[0x80, 0x80, 0x80]);
        }
    };
    for x in ox - 1..=ox + iw {
        dot(x, oy - 1);
        dot(x, oy + ih);
    }
    for y in oy - 1..=oy + ih {
        dot(ox - 1, y);
        dot(ox + iw, y);
    }
    out
}

thread_local! {
    /// 剛抓的那個視窗，內容最少要多大（[`save`] 拿來和圖的大小比）。
    static NEED: Cell<(f32, f32)> = const { Cell::new((0.0, 0.0)) };
    /// 視窗比內容小的圖：最下面、最右邊的東西（多半是按鈕）會被切掉。
    static LOW: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// 視窗的內容最少要多大。真的視窗不會比這個小（後端照它設最小的大小），所以圖也不能比它小。
fn needs(window: &MinimalSoftwareWindow) -> (f32, f32) {
    use slint::private_unstable_api::re_exports::{Orientation, VRc, WindowInner};
    WindowInner::from_pub(window)
        .try_component()
        .map_or((0.0, 0.0), |c| {
            let t = VRc::borrow_pin(&c);
            let of = |o| t.as_ref().layout_info(o).min;
            (of(Orientation::Horizontal), of(Orientation::Vertical))
        })
}

/// 對話框的圖照真的視窗的大小：原本要的大小放不下內容時開大（後端也是這樣）。顯示之後叫。
/// 先畫一次再量：有的對話框要畫過，按鈕的字才量得到寬。
fn grown(window: &MinimalSoftwareWindow, (w, h): (u32, u32)) -> (u32, u32) {
    let _ = grab(window, w, h, [0; 3]);
    let w = w.max(NEED.with(Cell::get).0.ceil() as u32);
    window.set_size(slint::PhysicalSize::new(w, h));
    // 會換行的內容，高和寬有關：寬定了再量高
    let _ = grab(window, w, h, [0; 3]);
    let h = h.max(NEED.with(Cell::get).1.ceil() as u32);
    window.set_size(slint::PhysicalSize::new(w, h));
    (w, h)
}

fn grab(window: &MinimalSoftwareWindow, w: u32, h: u32, bg: [u8; 3]) -> Vec<u8> {
    let mut buf = vec![PremultipliedRgbaColor::default(); (w * h) as usize];
    for _ in 0..3 {
        CLOCK.with(|c| c.set(c.get() + Duration::from_millis(16)));
        slint::platform::update_timers_and_animations();
        window.request_redraw();
        buf.fill(PremultipliedRgbaColor::default());
        window.draw_if_needed(|r| {
            r.render(&mut buf, w as usize);
        });
    }
    NEED.with(|n| n.set(needs(window)));
    let mut rgb = Vec::with_capacity((w * h * 3) as usize);
    for p in &buf {
        let a = u32::from(p.alpha);
        // 預乘過的顏色疊在背景上：c + bg × (1 − a)
        let over = |c: u8, b: u8| (u32::from(c) + u32::from(b) * (255 - a) / 255).min(255) as u8;
        rgb.extend_from_slice(&[
            over(p.red, bg[0]),
            over(p.green, bg[1]),
            over(p.blue, bg[2]),
        ]);
    }
    rgb
}

/// 合成的波形（出圖不載音檔）：有歌詞的那幾段大聲、其他小聲；畫法和 Studio 載入音訊後同一套。
fn sample_wave(view: &crate::studio_timeline::View, width: f64) -> slint::Image {
    const RATE: u32 = 8000;
    let lines = [(0.5, 2.7), (3.0, 4.4), (5.0, 7.1), (7.5, 9.0)];
    let samples: Vec<f32> = (0..RATE * 10)
        .map(|i| {
            let t = f64::from(i) / f64::from(RATE);
            let loud = lines.iter().any(|(a, b)| (*a..*b).contains(&t));
            let swell = 0.55 + 0.45 * (t * 11.0).sin().abs();
            let level = if loud { swell } else { 0.08 };
            (level * (t * 220.0 * std::f64::consts::TAU).sin()) as f32
        })
        .collect();
    let peaks = karastella_audio::peaks::Peaks::build(&karastella_audio::player::Pcm {
        sample_rate: RATE,
        channels: 1,
        samples: samples.into(),
    });
    let (w, h) = (width.round() as usize, 72_usize);
    let rgba = crate::studio_timeline::wave_mask(&peaks, view, w, h, 1.0);
    let mut buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(w as u32, h as u32);
    buf.make_mut_bytes().copy_from_slice(&rgba);
    slint::Image::from_rgba8(buf)
}

/// 同 [`grab`]，等漸變跑完再拍：內建的勾選框、下拉換狀態或深淺色時，顏色漸變 0.2 秒。
fn grab_settled(window: &MinimalSoftwareWindow, w: u32, h: u32, bg: [u8; 3]) -> Vec<u8> {
    let _ = grab(window, w, h, bg);
    CLOCK.with(|c| c.set(c.get() + Duration::from_millis(400)));
    grab(window, w, h, bg)
}

/// 最小的 PNG 寫法（不壓縮的 deflate 區塊；不用另外的套件）。
fn png(w: u32, h: u32, rgb: &[u8]) -> Vec<u8> {
    fn crc32(bytes: &[u8]) -> u32 {
        let mut c = 0xffff_ffffu32;
        for &b in bytes {
            c ^= u32::from(b);
            for _ in 0..8 {
                c = if c & 1 == 1 {
                    0xedb8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
            }
        }
        !c
    }
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut body = kind.to_vec();
        body.extend_from_slice(data);
        out.extend_from_slice(&body);
        out.extend_from_slice(&crc32(&body).to_be_bytes());
    }
    let row = (w * 3) as usize;
    let mut raw = Vec::with_capacity((row + 1) * h as usize);
    for y in 0..h as usize {
        raw.push(0);
        raw.extend_from_slice(&rgb[y * row..(y + 1) * row]);
    }
    // zlib：標頭、每 65535 位元組一個不壓縮的區塊、adler32
    let mut z = vec![0x78, 0x01];
    let blocks: Vec<&[u8]> = raw.chunks(65_535).collect();
    for (i, b) in blocks.iter().enumerate() {
        z.push(u8::from(i + 1 == blocks.len()));
        let n = b.len() as u16;
        z.extend_from_slice(&n.to_le_bytes());
        z.extend_from_slice(&(!n).to_le_bytes());
        z.extend_from_slice(b);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &x in &raw {
        a = (a + u32::from(x)) % 65_521;
        b = (b + a) % 65_521;
    }
    z.extend_from_slice(&((b << 16) | a).to_be_bytes());
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}

/// 一張圖：（檔名, 說明）。
struct Shot {
    file: String,
    caption: String,
}

/// 輸出資料夾：寫檔經沙箱。
struct Out {
    sb: karastella_core::sandbox::Sandbox,
    dir: PathBuf,
}

impl Out {
    fn write(&self, rel: &str, bytes: &[u8]) -> Result<(), String> {
        let p = self.dir.join(rel);
        if let Some(d) = p.parent() {
            self.sb.create_dir_all(d).map_err(|e| format!("{e:?}"))?;
        }
        self.sb
            .write_atomic(&p, bytes)
            .map(|_| ())
            .map_err(|e| format!("{e:?}"))
    }
}

fn save(out: &Out, shots: &mut Vec<Shot>, name: &str, caption: String, w: u32, h: u32, rgb: &[u8]) {
    let file = format!("{name}.png");
    let (nw, nh) = NEED.with(Cell::get);
    if nw > w as f32 + 0.5 || nh > h as f32 + 0.5 {
        LOW.with(|v| {
            v.borrow_mut()
                .push(format!("{name}：視窗 {w}×{h}，內容至少要 {nw:.0}×{nh:.0}"));
        });
    }
    if let Err(e) = out.write(&file, &png(w, h, rgb)) {
        println!("寫不出 {file}：{e}");
        return;
    }
    println!("{file}");
    shots.push(Shot { file, caption });
}

/// 介面語言：（設定值, 檔名用的代號）。
const LANGS: &[(&str, &str)] = &[("zh-Hant-TW", "zh"), ("ja", "ja"), ("en", "en")];
/// 設定視窗的兩種大小（預設 860 × 600、最小 720 × 480）。
const SETTINGS_SIZES: &[(u32, u32)] = &[(860, 600), (720, 480)];

/// 樣本設定：常見的一組（字重 900、陰影、明體）；只在輸出資料夾裡。
fn sample_config(lang: &str) -> String {
    format!(
        "settings_version = 1\n\n[general]\nui_language = \"{lang}\"\n\n[overlay]\n\
         script_font_map = {{ ja = [\"GenYoMin2 PJP\", \"Yu Gothic UI\"], zh-Hant = [\"GenYoMin2 TC\", \"Microsoft JhengHei\"], latin = [\"GenYoMin2 TC\"] }}\n\
         sweep_colors = {{ sung = \"#F4511E\" }}\nreading_display = \"ruby\"\n\n[overlay.fonts]\n\
         main = {{ shadow = \"#000000\", shadow_dx = 4, shadow_dy = 4, size = 36.0, weight = 900 }}\n\
         ruby = {{ shadow = \"#000000\", shadow_dx = 4, shadow_dy = 4, weight = 900 }}\n\
         translation = {{ shadow = \"#000000\", weight = 500 }}\n"
    )
}

/// 桌面歌詞的樣本：拉丁字母加逗號、片假名的長音、平假名、振假名（合成的句子，不是歌詞）。
const SAMPLE: &str = "[00:01.00]<00:01.00>Paper, <00:01.60>Lantern, <00:02.20>gyp<00:02.80>\n\
[00:03.00]<00:03.00>ホー<00:03.40>ルー<00:03.80>さん<00:04.20>は<00:04.40>窓辺<00:05.00>\n";
const SAMPLE_RUBY: &str = "@Ruby1=窓辺,まどべ\n";

/// 未唱的顏色（樣本設定沒改，白色）還剩幾個像素：三個色版都 ≥ 235。下一句淡一點（0.75），不會算進來。
fn unsung_pixels(rgb: &[u8]) -> usize {
    rgb.as_chunks::<3>()
        .0
        .iter()
        .filter(|p| p.iter().all(|&c| c >= 235))
        .count()
}

/// Android 的設定頁（平板與手機；tablet_settings 的欄位表照設定排出來；選項長的列一個選項一行）。
/// 補上桌面歌詞設定有的 12 項之後的樣子（藍圖 bp-android-settings-add）。
fn android_settings_shots(window: &MinimalSoftwareWindow, out: &Out, shots: &mut Vec<Shot>) {
    use slint::{ModelRc, VecModel};
    let (w, h) = (520u32, 3600u32);
    let layer =
        karastella_core::settings::parse_global(sample_config("zh-Hant-TW").as_bytes()).layer;
    let tr = |s: &str| crate::tc("LyricsSettings", "", s);
    let rows = crate::tablet_settings::rows(&layer, &tr, &["Noto Sans JP".to_string()]);
    let color = |c: &str| {
        let n = u32::from_str_radix(c.trim_start_matches('#'), 16).unwrap_or(0xffffff);
        slint::Color::from_rgb_u8((n >> 16) as u8, (n >> 8) as u8, n as u8)
    };
    let list: Vec<crate::TSRow> = rows
        .iter()
        .map(|r| crate::TSRow {
            label: r.label.clone().into(),
            kind: r.kind,
            options: ModelRc::new(VecModel::from(
                r.options
                    .iter()
                    .map(|x| slint::SharedString::from(x.as_str()))
                    .collect::<Vec<_>>(),
            )),
            current: r.current,
            on: r.on,
            value_text: r.value_text.clone().into(),
            colors: ModelRc::new(VecModel::from(
                r.colors.iter().map(|c| color(c)).collect::<Vec<_>>(),
            )),
            extra: ModelRc::new(VecModel::from(
                r.extra
                    .iter()
                    .map(|x| slint::SharedString::from(x.as_str()))
                    .collect::<Vec<_>>(),
            )),
        })
        .collect();
    let Ok(ui) = crate::LyricsView::new() else {
        return;
    };
    window.set_size(slint::PhysicalSize::new(w, h));
    let _ = ui.show();
    ui.set_settings_mode(true);
    ui.set_ts_title(crate::tc("TapTablet", "", "設定").into());
    ui.set_ts_reset_text(crate::tc("TapTablet", "", "預設").into());
    ui.set_ts_rows(ModelRc::new(VecModel::from(list)));
    let rgb = grab(window, w, h, [0x20, 0x20, 0x20]);
    save(
        out,
        shots,
        "android-settings",
        "Android 設定頁（桌面歌詞設定有的都補上；選項長的列一個選項一行）".to_string(),
        w,
        h,
        &rgb,
    );
    let _ = ui.hide();
}

fn lyrics_shots(
    window: &MinimalSoftwareWindow,
    out: &Out,
    shots: &mut Vec<Shot>,
    failed: &mut Vec<String>,
) {
    use karastella_core::display::{Display, Options};
    use karastella_core::formats::{FormatId, read::ReadOptions, read_as};
    let (w, h) = (1280u32, 320u32);
    let text = format!("{SAMPLE}{SAMPLE_RUBY}");
    let Some(Ok(read)) = read_as(FormatId::A2, text.as_bytes(), &ReadOptions::default()) else {
        println!("樣本讀不了");
        return;
    };
    // 演唱者的名牌（singer-display §4）：第一句一位、第二句兩位一起（合唱色）
    let mut doc = read.document;
    let ids: Vec<karastella_core::ir::Id> = (0..2)
        .filter_map(|k| karastella_core::ir::Id::new(800 + k))
        .collect();
    for (id, name) in ids.iter().zip(["甲乙", "ナナシ"]) {
        doc.singers.push(karastella_core::ir::Singer {
            id: *id,
            name: name.into(),
            reading: None,
            color: None,
            kind: karastella_core::ir::SingerKind::Person,
        });
    }
    if let Some(t) = doc.tracks.first_mut() {
        if let Some(l) = t.lines.get_mut(0) {
            l.singers = vec![ids[0]];
        }
        if let Some(l) = t.lines.get_mut(1) {
            l.singers = ids.clone();
        }
    }
    let layer =
        karastella_core::settings::parse_global(sample_config("zh-Hant-TW").as_bytes()).layer;
    let display = Display::build(
        &doc,
        &Options {
            reading: karastella_core::project::ReadingDisplay::Ruby,
            singers: Some(karastella_view::shown::singers_from(Some(&layer))),
            ..Options::default()
        },
    );
    let Ok(ui) = crate::LyricsView::new() else {
        println!("建不了桌面歌詞的畫面");
        return;
    };
    ui.set_overlay(true);
    ui.set_align_bottom(false);
    let timing = Rc::new(Cell::new(crate::Timing::default()));
    let mut host = crate::SlintHost::new(&ui, timing.clone());
    host.restyle(crate::look_for(Some(&layer)));
    let t2 = timing.clone();
    ui.on_lyric_time(move |_| t2.get().at(0.0) as f32);
    window.set_size(slint::PhysicalSize::new(w, h));
    let _ = ui.show();
    // 兩句各畫三個時間：剛開始、唱到一半、唱完
    for (line, times) in [(0, [1_000i64, 1_900, 2_900]), (1, [3_000, 3_900, 5_100])] {
        for (k, t) in times.iter().enumerate() {
            use karastella_view::present::Host;
            host.show(display.scene_at(*t), *t, false, 1.0, 0.0);
            ui.set_stamp(ui.get_stamp() + 1);
            let rgb = grab(window, w, h, [0x40, 0x40, 0x40]);
            let what = ["剛開始", "唱到一半", "唱完"][k];
            if k == 2 {
                let n = unsung_pixels(&rgb);
                if n > 0 {
                    failed.push(format!(
                        "lyrics-{line}-{k}：唱完了還有 {n} 個未唱顏色的像素"
                    ));
                }
            }
            save(
                out,
                shots,
                &format!("lyrics-{line}-{k}"),
                format!("桌面歌詞樣本 第 {} 句（{what}，{t} ms）", line + 1),
                w,
                h,
                &rgb,
            );
        }
    }
    // 製作資訊名牌：資訊行換成一列名牌；名牌式與字幕式各一張（合成的名字）
    {
        use karastella_view::present::Host;
        let src = "[00:00.00]唄：星野ミライ\n[00:00.50]作詞：鈴木文　作曲・編曲：森ハルト\n[00:01.00]ユイ(CV:春野サキ)、DJ-NOVA (RAP)\n[00:01.50]主題曲：作品「夏の約束」エンディングテーマ\n[00:02.00]はじまりの歌\n";
        if let Some(Ok(r)) = read_as(FormatId::A2, src.as_bytes(), &ReadOptions::default()) {
            let mut cd = r.document;
            if let Some(tr) = cd.tracks.first_mut() {
                for l in tr.lines.iter_mut().take(4) {
                    l.marks.info = true;
                }
            }
            let opts = Options {
                credits: true,
                lines: 6,
                ..Options::default()
            };
            let cdisp = Display::build(&cd, &opts);
            for (name, caption) in [("plate", false), ("caption", true)] {
                let mut look = crate::look_for(Some(&layer));
                look.credit_caption = caption;
                host.restyle(look);
                host.show(cdisp.scene_at(0), 0, false, 1.0, 0.0);
                ui.set_stamp(ui.get_stamp() + 1);
                let rgb = grab(window, w, h, [0x40, 0x40, 0x40]);
                save(
                    out,
                    shots,
                    &format!("lyrics-credits-{name}"),
                    format!(
                        "桌面歌詞的製作資訊名牌（{}）",
                        if caption { "字幕式" } else { "名牌式" }
                    ),
                    w,
                    h,
                    &rgb,
                );
            }
            host.restyle(crate::look_for(Some(&layer)));
        }
    }
    // 標成伴唱、強調的字（PV-570；authoring-conventions §4）：各種樣子，唱到伴唱的一半、唱到強調的一半
    {
        use karastella_core::ir::Part;
        use karastella_view::present::Host;
        let src = "[00:01.00]<00:01.00>ひかる<00:01.60>かぜに<00:02.20>（ラララ）<00:03.00>の<00:03.20>って<00:03.60>いく<00:04.20>\n";
        if let Some(Ok(r)) = read_as(FormatId::A2, src.as_bytes(), &ReadOptions::default()) {
            let mut doc = r.document;
            if let Some(l) = doc.tracks.first_mut().and_then(|t| t.lines.first_mut()) {
                for (i, w) in l.words.iter_mut().enumerate() {
                    w.part = (i == 2).then_some(Part::Backing);
                    w.emphasis = i == 3 || i == 4;
                }
            }
            let pdisp = Display::build(&doc, &Options::default());
            for (part, emphasis, what) in [
                ("dim", "line", "伴唱淡化、強調加底線（預設）"),
                ("dim_small", "large", "伴唱淡化並縮小、強調放大"),
                ("plain", "plain", "都不區分"),
            ] {
                let cfg = karastella_core::settings::parse_global(
                    format!(
                        "[overlay]\npart_style = \"{part}\"\nemphasis_style = \"{emphasis}\"\n"
                    )
                    .as_bytes(),
                );
                let mut look = crate::look_for(Some(&layer));
                look.units = karastella_view::look::look(cfg.layer.get(&["overlay"])).units;
                host.restyle(look);
                for (k, at) in [2_600i64, 3_400].into_iter().enumerate() {
                    host.show(pdisp.scene_at(at), at, false, 1.0, 0.0);
                    ui.set_stamp(ui.get_stamp() + 1);
                    let rgb = grab(window, w, h, [0x40, 0x40, 0x40]);
                    save(
                        out,
                        shots,
                        &format!("lyrics-part-{part}-{emphasis}-{k}"),
                        format!("桌面歌詞標成伴唱、強調的字：{what}"),
                        w,
                        h,
                        &rgb,
                    );
                }
            }
            host.restyle(crate::look_for(Some(&layer)));
        }
    }
    // 前奏倒數的三個點（畫的圓，不靠字型的 ●）：第一句之前、三個點都亮
    {
        use karastella_view::present::Host;
        host.show(display.scene_at(500), 500, false, 1.0, 0.0);
    }
    ui.set_cd_row(0);
    ui.set_cd_start(-100_000.0);
    ui.set_cd_end(100_000.0);
    ui.set_stamp(ui.get_stamp() + 1);
    let rgb = grab(window, w, h, [0x40, 0x40, 0x40]);
    save(
        out,
        shots,
        "lyrics-countdown",
        "桌面歌詞樣本 前奏倒數（500 ms）".to_string(),
        w,
        h,
        &rgb,
    );
    ui.set_cd_row(-1);
    // 窄的視窗：太長的那一句跟著掃光平移（平移的裁切框不能切到 g、y、p 的下緣）
    let (nw, nh) = (340u32, 200u32);
    window.set_size(slint::PhysicalSize::new(nw, nh));
    {
        use karastella_view::present::Host;
        host.show(display.scene_at(2_500), 2_500, false, 1.0, 0.0);
    }
    ui.set_stamp(ui.get_stamp() + 1);
    let rgb = grab(window, nw, nh, [0x40, 0x40, 0x40]);
    save(
        out,
        shots,
        "lyrics-narrow",
        "桌面歌詞樣本 窄視窗平移中（2500 ms）".to_string(),
        nw,
        nh,
        &rgb,
    );
    // 互動模式右上角的時間微調（完成後和藍圖 s66d-nudge-* 對照）：電腦版（提示）、
    // 準備對齊、Android（有把手、觸控尺寸、說明靠左、展開那一排）
    window.set_size(slint::PhysicalSize::new(w, h));
    {
        use karastella_view::present::Host;
        host.show(display.scene_at(2_500), 2_500, false, 1.0, 0.0);
    }
    ui.set_hint(crate::tc("Lyrics", "", "互動模式：可拖移；按 Esc 或從系統匣結束").into());
    ui.set_interactive(true);
    let mut nd = crate::nudge::Nudge::default();
    let cases: [(&str, &str, bool, u8); 3] = [
        (
            "lyrics-nudge-pc",
            "桌面歌詞 互動模式的時間微調（電腦版；按了＋之後的提示）",
            false,
            0,
        ),
        (
            "lyrics-nudge-align",
            "桌面歌詞 互動模式的時間微調（準備對齊）",
            false,
            1,
        ),
        (
            "lyrics-nudge-touch",
            "浮動歌詞 互動模式的時間微調（Android：觸控尺寸、展開那一排）",
            true,
            2,
        ),
    ];
    for (name, caption, touch, step) in cases {
        nd.reset();
        match step {
            0 => nd.toast(crate::nudge::changed_text(120, 50), 0.0),
            1 => nd.arm(),
            _ => nd.more = true,
        }
        ui.set_grips(touch);
        if touch {
            ui.set_hint(crate::tc("TapTablet", "", crate::TOUCH_HINT).into());
        }
        nd.show(&ui, 120, step == 2, 0.0);
        ui.set_stamp(ui.get_stamp() + 1);
        let rgb = grab(window, w, h, [0x40, 0x40, 0x40]);
        save(out, shots, name, caption.to_string(), w, h, &rgb);
    }
    ui.set_grips(false);
    ui.set_interactive(false);
    let _ = ui.hide();
}

/// 桌面歌詞的裁切（「一階一階調大陰影、外框，可視內容都不應該被裁切」）：
/// 外框 0～8 px、陰影 ±20 px（設定的上限，skin.rs 的值域）四個方向、靠左／靠右／置中、字級 140%，
/// 視窗照內容的高度（和桌面歌詞擺視窗一樣），四邊最外圈一個像素都不能有墨水（有＝字、外框或陰影超出視窗被切掉）。
/// 主歌詞、ルビ、下一句都設同樣的外框與陰影；歌詞有 g、y、p 的下緣與ルビ。最極端的幾組另外存圖。
/// 名牌的讀音（singer-display §3.7）：不顯示／標準、合成一個名牌、大；讀音畫在名牌裡、只標漢字。
/// 第一句一位（全是漢字），第二句兩位（上下疊；名字有假名的部分不標）。
fn plate_ruby_shots(window: &MinimalSoftwareWindow, out: &Out, shots: &mut Vec<Shot>) {
    use karastella_core::display::{Display, Options};
    use karastella_core::formats::{FormatId, read::ReadOptions, read_as};
    use karastella_view::present::Host;
    let (w, h) = (1280u32, 320u32);
    let text = format!("{SAMPLE}{SAMPLE_RUBY}");
    let Some(Ok(read)) = read_as(FormatId::A2, text.as_bytes(), &ReadOptions::default()) else {
        return;
    };
    let mut doc = read.document;
    let ids: Vec<karastella_core::ir::Id> = (0..3)
        .filter_map(|k| karastella_core::ir::Id::new(900 + k))
        .collect();
    for (id, (name, reading)) in ids.iter().zip([
        ("月影", "つきかげ"),
        ("春風リコ", "はるかぜリコ"),
        ("星川ミオ", "ほしかわミオ"),
    ]) {
        doc.singers.push(karastella_core::ir::Singer {
            id: *id,
            name: name.into(),
            reading: Some(reading.into()),
            color: None,
            kind: karastella_core::ir::SingerKind::Person,
        });
    }
    if let Some(t) = doc.tracks.first_mut() {
        if let Some(l) = t.lines.get_mut(0) {
            l.singers = vec![ids[0]];
        }
        if let Some(l) = t.lines.get_mut(1) {
            l.singers = vec![ids[1], ids[2]];
        }
    }
    for (file, caption, scale, merged) in [
        ("plate-ruby-off", "名牌的讀音：不顯示", 0.0, false),
        (
            "plate-ruby-on",
            "名牌的讀音：標準 0.55 倍（各自名牌、上下疊）",
            karastella_view::look::PLATE_RUBY_SCALE,
            false,
        ),
        (
            "plate-ruby-merged",
            "名牌的讀音：標準 0.55 倍（合成一個名牌）",
            karastella_view::look::PLATE_RUBY_SCALE,
            true,
        ),
        (
            "plate-ruby-large",
            "名牌的讀音：大 0.7 倍（各自名牌、上下疊）",
            0.7,
            false,
        ),
    ] {
        let layer =
            karastella_core::settings::parse_global(sample_config("zh-Hant-TW").as_bytes()).layer;
        let mut so = karastella_view::shown::singers_from(Some(&layer));
        so.merged = merged;
        let display = Display::build(
            &doc,
            &Options {
                reading: karastella_core::project::ReadingDisplay::Ruby,
                singers: Some(so),
                ..Options::default()
            },
        );
        let Ok(ui) = crate::LyricsView::new() else {
            return;
        };
        ui.set_overlay(true);
        ui.set_align_bottom(false);
        let timing = Rc::new(Cell::new(crate::Timing::default()));
        let mut host = crate::SlintHost::new(&ui, timing.clone());
        let mut lk = crate::look_for(Some(&layer));
        lk.plate_ruby_scale = scale;
        host.restyle(lk);
        let t2 = timing.clone();
        ui.on_lyric_time(move |_| t2.get().at(0.0) as f32);
        window.set_size(slint::PhysicalSize::new(w, h));
        let _ = ui.show();
        for (k, t) in [1_900i64, 3_900].iter().enumerate() {
            host.show(display.scene_at(*t), *t, false, 1.0, 0.0);
            ui.set_stamp(ui.get_stamp() + 1);
            let rgb = grab(window, w, h, [0x40, 0x40, 0x40]);
            save(
                out,
                shots,
                &format!("{file}-{k}"),
                format!("{caption}，第 {} 句在唱（{t} ms）", k + 1),
                w,
                h,
                &rgb,
            );
        }
        let _ = ui.hide();
    }
}

/// 每段字自己的字框不能切到外框（切到時主歌詞、ルビ、翻譯的左上邊會缺，「ソ」下面多一條直線＝
/// 下一個字的外框左緣）：大字、6 px 藍外框、白字、洋紅底、靠左（`edge-probe-*`）。
/// 自動檢查：外框沒被切時，左半圈會畫到字的起點（視窗左邊留的邊）左邊；被字框切掉時墨水不會越過起點。
fn edge_probe_shots(
    window: &MinimalSoftwareWindow,
    out: &Out,
    shots: &mut Vec<Shot>,
    failed: &mut Vec<String>,
) {
    use karastella_core::display::{Display, Options};
    use karastella_core::formats::{FormatId, read::ReadOptions, read_as};
    use karastella_view::present::Host;
    const BG: [u8; 3] = [0xff, 0x00, 0xff];
    let lrc = "@Ruby1=窓,まど\n@Ruby2=夕暮,ゆうぐれ\n@Ruby3=歩,ある\n\
               [00:01.00]<00:01.00>窓<00:01.40>に<00:01.60>も<00:01.80>夕暮<00:02.60>\n\
               [00:03.00]<00:03.00>ラ<00:03.20>ン<00:03.40>タ<00:03.60>ン<00:03.80>歩<00:04.20>ける<00:04.80>\n";
    let Some(Ok(read)) = read_as(FormatId::A2, lrc.as_bytes(), &ReadOptions::default()) else {
        return;
    };
    let (w, h) = (1280u32, 420u32);
    for (tag, at) in [("unsung", 500_i64), ("half", 1_500)] {
        let role = "{ outline = \"#0040ff\", outline_width = 6.0, size = 72.0, weight = 900 }";
        let cfg = format!(
            "settings_version = 1\n\n[overlay]\nalign = \"left\"\nreading_display = \"ruby\"\n\
             script_font_map = {{ ja = [\"GenYoMin2 PJP\", \"Yu Gothic UI\"], zh-Hant = [\"GenYoMin2 TC\", \"Microsoft JhengHei\"] }}\n\
             sweep_colors = {{ sung = \"#F4511E\" }}\n\n[overlay.fonts]\nmain = {role}\nruby = {role}\n"
        );
        let layer = karastella_core::settings::parse_global(cfg.as_bytes()).layer;
        let display = Display::build(
            &read.document,
            &Options {
                reading: karastella_core::project::ReadingDisplay::Ruby,
                ..Options::default()
            },
        );
        let Ok(ui) = crate::LyricsView::new() else {
            return;
        };
        ui.set_overlay(true);
        ui.set_align_bottom(false);
        let timing = Rc::new(Cell::new(crate::Timing::default()));
        let mut host = crate::SlintHost::new(&ui, timing.clone());
        host.restyle(crate::look_for(Some(&layer)));
        let t2 = timing.clone();
        ui.on_lyric_time(move |_| t2.get().at(0.0) as f32);
        window.set_size(slint::PhysicalSize::new(w, h));
        let _ = ui.show();
        host.show(display.scene_at(at), at, false, 1.0, 0.0);
        ui.set_stamp(ui.get_stamp() + 1);
        let _ = grab(window, w, h, BG);
        let rgb = grab(window, w, h, BG);
        let look = crate::look_for(Some(&layer));
        let origin = crate::side_bleed(&look, -1.0) as u32;
        let left = (0..w).find(|&x| {
            (0..h).any(|y| {
                let i = ((y * w + x) * 3) as usize;
                rgb[i..i + 3] != BG
            })
        });
        if left.is_none_or(|x| x + 2 > origin) {
            failed.push(format!(
                "edge-probe-{tag}：外框的左半圈被字框切掉（最左的墨水 {left:?}、字的起點 {origin}）"
            ));
        }
        save(
            out,
            shots,
            &format!("edge-probe-{tag}"),
            format!("每段字的字框與外框（{tag}）"),
            w,
            h,
            &rgb,
        );
        let _ = ui.hide();
    }
}

fn bleed_shots(
    window: &MinimalSoftwareWindow,
    out: &Out,
    shots: &mut Vec<Shot>,
    failed: &mut Vec<String>,
) {
    use karastella_core::display::{Display, Options};
    use karastella_core::formats::{FormatId, read::ReadOptions, read_as};
    use karastella_view::present::Host;
    const BG: [u8; 3] = [0xff, 0x00, 0xff];
    let lrc = "@Ruby1=空,そら\n\
               [00:01.00]<00:01.00>Jumpy <00:01.60>glyph <00:02.20>空<00:02.80>\n\
               [00:03.00]<00:03.00>quay <00:03.40>gypsy<00:04.00>\n";
    let Some(Ok(read)) = read_as(FormatId::A2, lrc.as_bytes(), &ReadOptions::default()) else {
        failed.push("裁切：樣本讀不了".into());
        return;
    };
    let w = 1000u32;
    let mut checked = 0;
    for align in ["left", "right", "center"] {
        for ow in [0.0, 2.0, 4.0, 8.0] {
            for (dx, dy) in [(0, 0), (20, 20), (-20, -20), (20, -20), (-20, 20)] {
                let role = format!(
                    "{{ outline = \"#000000\", outline_width = {ow:.1}, shadow = \"#202020\", shadow_dx = {dx}, shadow_dy = {dy}, size = 36.0, weight = 900 }}"
                );
                let cfg = format!(
                    "settings_version = 1\n\n[overlay]\nfont_scale = 140\nalign = \"{align}\"\nreading_display = \"ruby\"\n\
                     sweep_colors = {{ sung = \"#F4511E\" }}\n\n[overlay.fonts]\nmain = {role}\nruby = {role}\n"
                );
                let layer = karastella_core::settings::parse_global(cfg.as_bytes()).layer;
                let display = Display::build(
                    &read.document,
                    &Options {
                        reading: karastella_core::project::ReadingDisplay::Ruby,
                        ..Options::default()
                    },
                );
                let Ok(ui) = crate::LyricsView::new() else {
                    failed.push("裁切：建不了桌面歌詞的畫面".into());
                    return;
                };
                ui.set_overlay(true);
                ui.set_align_bottom(true);
                let timing = Rc::new(Cell::new(crate::Timing::default()));
                let mut host = crate::SlintHost::new(&ui, timing.clone());
                host.restyle(crate::look_for(Some(&layer)));
                let t2 = timing.clone();
                ui.on_lyric_time(move |_| t2.get().at(0.0) as f32);
                // 先用很高的視窗排一次，量內容的高，再照它把視窗縮到和桌面歌詞一樣
                window.set_size(slint::PhysicalSize::new(w, 900));
                let _ = ui.show();
                host.show(display.scene_at(1_900), 1_900, false, 1.0, 0.0);
                ui.set_stamp(ui.get_stamp() + 1);
                let _ = grab(window, w, 900, BG);
                let h = ui.get_content_height().ceil().max(1.0) as u32;
                window.set_size(slint::PhysicalSize::new(w, h));
                ui.set_stamp(ui.get_stamp() + 1);
                let rgb = grab(window, w, h, BG);
                let ink = |x: u32, y: u32| {
                    let i = ((y * w + x) * 3) as usize;
                    rgb[i..i + 3] != BG
                };
                // Slint 1.19 起軟體繪製也畫外框（1.18 只有 GPU 的繪製端畫，當時要預留外框粗細的一圈來推算）：
                // 畫出來的就是實際的樣子，最外一圈 1 px 有墨水＝被視窗切到（升 1.19.1 時改）
                let band = 1_u32;
                let rows_in = |ys: std::ops::Range<u32>| {
                    (0..w).filter(|&x| ys.clone().any(|y| ink(x, y))).count()
                };
                let cols_in = |xs: std::ops::Range<u32>| {
                    (0..h).filter(|&y| xs.clone().any(|x| ink(x, y))).count()
                };
                let edges = [
                    ("上", rows_in(0..band.min(h))),
                    ("下", rows_in(h.saturating_sub(band)..h)),
                    ("左", cols_in(0..band.min(w))),
                    ("右", cols_in(w.saturating_sub(band)..w)),
                ];
                let cut: Vec<String> = edges
                    .iter()
                    .filter(|e| e.1 > 0)
                    .map(|(s, n)| format!("{s}緣 {n} px"))
                    .collect();
                let name = format!("bleed-{align}-o{ow:.0}-x{dx}-y{dy}");
                if !cut.is_empty() {
                    failed.push(format!("裁切 {name}（視窗 {w}×{h}）：{}", cut.join("、")));
                }
                let extreme = ow == 8.0 && dx != 0;
                if extreme || !cut.is_empty() {
                    save(
                        out,
                        shots,
                        &name,
                        format!(
                            "桌面歌詞的裁切：{align}、外框 {ow} px、陰影 ({dx}, {dy})、字級 140%"
                        ),
                        w,
                        h,
                        &rgb,
                    );
                }
                checked += 1;
                let _ = ui.hide();
            }
        }
    }
    println!("裁切：檢查了 {checked} 組");
}

/// 桌面歌詞在非整數縮放的螢幕上不能被視窗切到（100% 時沒事、放大時基線以下可能被切）：
/// 100%／125%／150%／175%，上下兩種排法，視窗的高照桌面歌詞擺視窗的算法（`place::content_for_place`＋`place`），
/// 上下最外一列不能有墨水（有＝g、y、p 的下緣或ルビ被視窗切到）。每個縮放存一張圖。
fn scale_shots(
    window: &MinimalSoftwareWindow,
    out: &Out,
    shots: &mut Vec<Shot>,
    failed: &mut Vec<String>,
) {
    use karastella_core::display::{Display, Options};
    use karastella_core::formats::{FormatId, read::ReadOptions, read_as};
    use karastella_view::place;
    use karastella_view::present::Host;
    const BG: [u8; 3] = [0xff, 0x00, 0xff];
    let lrc = "@Ruby1=空,そら\n\
               [00:01.00]<00:01.00>Jumpy <00:01.60>glyph <00:02.20>空<00:02.80>\n\
               [00:03.00]<00:03.00>quay <00:03.40>gypsy<00:04.00>\n";
    let Some(Ok(read)) = read_as(FormatId::A2, lrc.as_bytes(), &ReadOptions::default()) else {
        failed.push("縮放：樣本讀不了".into());
        return;
    };
    let layer =
        karastella_core::settings::parse_global(sample_config("zh-Hant-TW").as_bytes()).layer;
    let display = Display::build(
        &read.document,
        &Options {
            reading: karastella_core::project::ReadingDisplay::Ruby,
            ..Options::default()
        },
    );
    let area = place::Rect {
        x: 0,
        y: 0,
        w: 4000,
        h: 4000,
    };
    let mut checked = 0;
    for scale in [1.0_f32, 1.25, 1.5, 1.75] {
        for bottom in [true, false] {
            let Ok(ui) = crate::LyricsView::new() else {
                failed.push("縮放：建不了桌面歌詞的畫面".into());
                return;
            };
            window.dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged {
                scale_factor: scale,
            });
            ui.set_overlay(true);
            ui.set_align_bottom(bottom);
            let timing = Rc::new(Cell::new(crate::Timing::default()));
            let mut host = crate::SlintHost::new(&ui, timing.clone());
            host.restyle(crate::look_for(Some(&layer)));
            let t2 = timing.clone();
            ui.on_lyric_time(move |_| t2.get().at(0.0) as f32);
            let w = (900.0 * scale).round() as u32;
            // 先用很高的視窗排一次量內容，再照桌面歌詞的算法擺高度
            window.set_size(slint::PhysicalSize::new(w, 2000));
            let _ = ui.show();
            host.show(display.scene_at(1_900), 1_900, false, 1.0, 0.0);
            ui.set_stamp(ui.get_stamp() + 1);
            let _ = grab(window, w, 2000, BG);
            let s = f64::from(scale);
            let content = place::content_for_place(f64::from(ui.get_content_height()), s);
            let lay = place::Layout::default();
            let h = place::place(&lay, area, content, 36.0 * s, None, None)
                .h
                .max(1) as u32;
            window.set_size(slint::PhysicalSize::new(w, h));
            ui.set_stamp(ui.get_stamp() + 1);
            let rgb = grab(window, w, h, BG);
            let row_ink = |y: u32| {
                (0..w)
                    .filter(|&x| {
                        let i = ((y * w + x) * 3) as usize;
                        rgb[i..i + 3] != BG
                    })
                    .count()
            };
            let (top, low) = (row_ink(0), row_ink(h - 1));
            let pct = (scale * 100.0).round();
            let how = if bottom { "下" } else { "上" };
            let name = format!("scale-{pct:.0}-{}", if bottom { "bottom" } else { "top" });
            if top > 0 || low > 0 {
                failed.push(format!(
                    "縮放 {pct:.0}%（貼{how}，視窗 {w}×{h}）：上緣 {top} px、下緣 {low} px 被切"
                ));
            }
            if bottom || top > 0 || low > 0 {
                save(
                    out,
                    shots,
                    &name,
                    format!("桌面歌詞 縮放 {pct:.0}%、貼{how}（視窗 {w}×{h}）"),
                    w,
                    h,
                    &rgb,
                );
            }
            checked += 1;
            let _ = ui.hide();
        }
    }
    window.dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 1.0 });
    println!("縮放：檢查了 {checked} 組");
}

/// 複製時間、貼上時間的樣稿（time-clipboard §5）：
/// 特殊貼上的新版面、影響預覽的摘要（真的 StudioImpactDialog）、一個都沒對上、只有一站的狀態列、多段選取（主視窗）、
/// 多段時的整段平移（真的 StudioTransformDialog）。句子是合成的、數字和 Qt 版實際畫面同一組。
fn timeclip_shots(window: &MinimalSoftwareWindow, out: &Out, shots: &mut Vec<Shot>) {
    use crate::studio_impact::{Outcome, Pick, Row};
    let mut one = |name: &str,
                   caption: &str,
                   (w, h): (u32, u32),
                   show: &dyn Fn() -> bool,
                   hide: &dyn Fn()| {
        window.set_size(slint::PhysicalSize::new(w, h));
        if show() {
            let (w, h) = grown(window, (w, h));
            let rgb = grab(window, w, h, [0xf3, 0xf3, 0xf3]);
            save(out, shots, name, caption.to_string(), w, h, &rgb);
            hide();
        }
    };
    if let Some(d) = crate::blueprint::paste_times_65_sample() {
        one(
            "bp-timeclip-paste",
            "藍圖樣稿（Rust 版）：特殊貼上——貼法＋平移",
            (520, 360),
            &|| d.show().is_ok(),
            &|| drop(d.hide()),
        );
    }
    if let Ok(d) = crate::StudioImpactDialog::new() {
        let row = |line: &str, place: &str, after: &str, result: Outcome, choice: &str| Row {
            line: line.into(),
            place: place.into(),
            before: "—".into(),
            after: after.into(),
            result,
            lost: "—".into(),
            choice: choice.into(),
            pick: Pick::None,
            jump: None,
            readings: 0,
        };
        let rows = [
            row(
                "5",
                "朝の光が窓に届く",
                "貼了 8 個",
                Outcome::Modified,
                "全部對上",
            ),
            row(
                "6",
                "静かな部屋で",
                "貼了 0 個",
                Outcome::Skipped,
                "未對上：静かな部屋で",
            ),
            row(
                "7",
                "遠い空を見上げる",
                "貼了 2 個",
                Outcome::Modified,
                "未對上：遠、空、見、上、げ、る；略過 1 站（早於 0 或會逆序）",
            ),
        ];
        d.set_window_title("特殊貼上（只貼時間）（預覽）".into());
        d.set_only_text(
            crate::tc("Impact", "", "只看將捨棄的(&L)")
                .replace("(&L)", "")
                .into(),
        );
        crate::studio_impact::fill(
            &d,
            &rows,
            "貼法：照相同的字　平移：每一行對齊目標行原本的行頭（+11500 ms）\n\
             已貼上 10 個、未對上 11 個（列於右側）；平移後早於 0 或會造成時間逆序的不寫入。略過 1 站。",
            0,
            Some(10),
        );
        d.set_hint("按兩下一列跳至位置；套用後可用 Ctrl+Z 復原。".into());
        d.set_cancel_text(crate::tc("Options", "", "取消").into());
        one(
            "bp-timeclip-preview",
            "藍圖樣稿（Rust 版）：影響預覽——寫明貼法與每一行的平移",
            (1000, 360),
            &|| d.show().is_ok(),
            &|| drop(d.hide()),
        );
    }
    if let Some(d) = crate::blueprint::no_match_sample() {
        one(
            "bp-timeclip-nomatch",
            "藍圖樣稿（Rust 版）：一個都沒對上",
            (400, 210),
            &|| d.show().is_ok(),
            &|| drop(d.hide()),
        );
    }
    for (which, caption) in [
        (
            "single",
            "藍圖樣稿（Rust 版）：只複製一站——直接寫上去，狀態列說明",
        ),
        (
            "multi",
            "藍圖樣稿（Rust 版）：不連續的多段選取（歌詞表、時間軸、狀態列）",
        ),
    ] {
        if let Some(bp) = crate::blueprint::studio_main_timeclip(which) {
            one(
                &format!("bp-timeclip-{which}"),
                caption,
                (1440, 900),
                &|| bp.show().is_ok(),
                &|| drop(bp.hide()),
            );
        }
    }
    if let Ok(d) = crate::StudioTransformDialog::new() {
        let t = crate::studio_transform::Transform::new(false, true, None);
        crate::studio_transform::texts(&d, &t);
        let v = crate::studio_transform::View {
            summary: "動到 2 行、17 個時間；最早 00:00.500 → 00:00.400，最晚 00:07.100 → 00:07.000"
                .into(),
            issues: String::new(),
            others_off: false,
            can_apply: true,
            ..sample_transform()
        };
        crate::studio_transform::fill(&d, &t, &v);
        d.set_delta(-100);
        d.set_note(
            "選取的 2 段——第 1 行、第 3 行（共 2 行）。每一段平移相同的量；未選取的行不變更。"
                .into(),
        );
        one(
            "bp-timeclip-shift",
            "藍圖樣稿（Rust 版）：多段時的整段平移",
            (600, 560),
            &|| d.show().is_ok(),
            &|| drop(d.hide()),
        );
    }
}

/// 平移、縮放對話框的樣本：範圍與改前改後的清單。
fn sample_transform() -> crate::studio_transform::View {
    use karastella_core::edit::session::TransformWhat as W;
    let row = |line: &str, what: W, word: Option<usize>, text: &str, before: i64| {
        crate::studio_transform::Row {
            line: line.into(),
            place: crate::studio_transform::what_text(what, word, text),
            before: crate::studio_table::time_text(before),
            after: crate::studio_table::time_text(before + 120),
        }
    };
    crate::studio_transform::View {
        range: crate::tc("Transform", "", "第 {0}～{1} 行，共 {2} 行、{3} 個單位")
            .replace("{0}", "1")
            .replace("{1}", "3")
            .replace("{2}", "3")
            .replace("{3}", "9"),
        rows: vec![
            row("1", W::Head, None, "", 12_800),
            row("1", W::Unit, Some(0), "き", 12_800),
            row("1", W::Unit, Some(1), "ら", 13_100),
            row("1", W::Reading, Some(1), "ら", 13_250),
            row("1", W::End, None, "", 14_000),
        ],
        ..Default::default()
    }
}

/// 畫全部，回傳（寫了幾張, 沒過的檢查）。`out`：輸出資料夾（相對於目前的資料夾，或在它底下的絕對路徑）。
/// Android 的單一視窗（design/tablet-adaptation §9 A-3、PV-434）：Studio 的對話框疊在主視窗上——底下那一層的截圖
/// 變暗當底、對話框照 PC 的大小置中、上面一條標題列（觸控尺寸、平板 1280×800）。每個都要開得起來，
/// 關掉之後主視窗逐像素回到疊之前的樣子。有現成樣本的畫出內容；其餘不填內容，只驗開、關、回到主視窗。
fn android_stack_shots(
    window: &MinimalSoftwareWindow,
    out: &Out,
    shots: &mut Vec<Shot>,
    failed: &mut Vec<String>,
) {
    use crate::window_stack as ws;
    const BG: [u8; 3] = [0xf3, 0xf3, 0xf3];
    let (w, h) = (1280u32, 800u32);
    window.set_size(slint::PhysicalSize::new(w, h));
    let Ok(base) = crate::StudioWindow::new() else {
        failed.push("Android：建不了 Studio 主視窗".into());
        return;
    };
    base.global::<crate::Kit>().set_touch(true);
    let tr = base.global::<crate::StudioTransport>();
    tr.set_has_audio(true);
    tr.set_duration_ms(240_000.0);
    tr.set_position_ms(61_500.0);
    tr.set_time_text("01:01.500 / 04:00.000".into());
    tr.set_audio_text("01 Song.flac".into());
    ws::single_window(true);
    if let Err(e) = ws::set_base(&base) {
        failed.push(format!("Android：主視窗放不上去：{e}"));
        ws::single_window(false);
        return;
    }
    let base_rgb = grab(window, w, h, BG);
    save(
        out,
        shots,
        "android-base",
        "Android：Studio 主視窗（對話框疊在它上面）".into(),
        w,
        h,
        &base_rgb,
    );
    let mut n = 0usize;
    macro_rules! stack {
        ($name:expr, $caption:expr, $made:expr) => {{
            match $made {
                Ok(d) => {
                    d.global::<crate::Kit>().set_touch(true);
                    match ws::show(&d) {
                        Err(e) => failed.push(format!("Android：{} 開不起來：{e}", $name)),
                        Ok(()) => {
                            n += 1;
                            let rgb = grab(window, w, h, BG);
                            save(
                                out,
                                shots,
                                &format!("android-{}", $name),
                                format!("Android：{}（疊在 Studio 上）", $caption),
                                w,
                                h,
                                &rgb,
                            );
                            if ws::depth() != 1 {
                                failed.push(format!("Android：{} 疊了 {} 層", $name, ws::depth()));
                            }
                            if rgb == base_rgb {
                                failed.push(format!("Android：{} 疊上去畫面沒變", $name));
                            }
                            let (nw, nh) = ws::needed(&d);
                            if nw > w as f32 || nh > h as f32 {
                                failed.push(format!(
                                    "Android：{} 放不下，按鈕可能按不到（要 {nw:.0}×{nh:.0}，畫面 {w}×{h}）",
                                    $name
                                ));
                            }
                            let _ = ws::hide(&d);
                            if ws::depth() != 0 || grab(window, w, h, BG) != base_rgb {
                                failed.push(format!("Android：關掉 {} 之後沒回到主視窗", $name));
                            }
                            // 直放再開一次：第二次打開不可以被拉成整個畫面高、每個按鈕都在畫面裡
                            window.set_size(slint::PhysicalSize::new(h, w));
                            if ws::show(&d).is_ok() {
                                let rgb = grab(window, h, w, BG);
                                save(
                                    out,
                                    shots,
                                    &format!("android-port-{}", $name),
                                    format!("Android 直放：{}（第二次打開）", $caption),
                                    h,
                                    w,
                                    &rgb,
                                );
                                let (nw, nh) = ws::needed(&d);
                                if nw > h as f32 || nh > w as f32 {
                                    failed.push(format!(
                                        "Android 直放：{} 放不下，按鈕可能按不到（要 {nw:.0}×{nh:.0}，畫面 {h}×{w}）",
                                        $name
                                    ));
                                }
                                let _ = ws::hide(&d);
                            }
                            window.set_size(slint::PhysicalSize::new(w, h));
                            let _ = grab(window, w, h, BG);
                        }
                    }
                }
                Err(e) => failed.push(format!("Android：建不了 {}：{e}", $name)),
            }
        }};
    }
    // 有內容的樣本
    // 畫面上的訊息框（和藍圖 bp-amsg-* 對照）
    for (name, cap, kind, title, body, buttons, primary, danger) in [
        (
            "message-unsaved",
            "訊息框：未儲存的變更",
            1,
            "未儲存的變更",
            "「demo.ktnproj」已經變更。\n\n要儲存變更嗎？",
            &["取消", "不儲存", "儲存"][..],
            2,
            false,
        ),
        (
            "message-replace",
            "訊息框：檔案已存在",
            1,
            "匯出歌詞",
            "「song.lrc」已經存在（修改日期：2000-01-01 00:00）。\n\n要取代現有的檔案嗎？取代後，原有的內容將無法復原。",
            &["取消", "取代"][..],
            1,
            true,
        ),
        (
            "message-error",
            "訊息框：錯誤",
            2,
            "無法開啟檔案",
            "無法讀取「song.lrc」。檔案不存在，或您沒有讀取這個檔案的權限。",
            &["確定"][..],
            0,
            false,
        ),
    ] {
        stack!(
            name,
            cap,
            crate::StudioMessage::new().inspect(|d| {
                d.set_window_title(title.into());
                d.set_kind(kind);
                d.set_body(body.into());
                let labels: Vec<slint::SharedString> = buttons
                    .iter()
                    .map(|b| {
                        let ctx = if *b == "取代" { "Finding" } else { "Message" };
                        crate::tc(ctx, "", b).into()
                    })
                    .collect();
                d.set_buttons(std::rc::Rc::new(slint::VecModel::from(labels)).into());
                d.set_primary(primary);
                d.set_default_index(if danger { 0 } else { primary });
                d.set_danger(danger);
            })
        );
    }
    stack!(
        "export",
        "匯出歌詞",
        crate::StudioExportDialog::new().inspect(|d| {
            crate::studio_export::dialog_texts(d);
            d.set_path("D:\\Karastella\\01 Song.lrc".into());
            d.set_can_export(true);
        })
    );
    stack!(
        "calibration",
        "延遲校正",
        crate::StudioCalibrationDialog::new().inspect(|d| {
            crate::calibration::dialog_texts(d);
        })
    );
    stack!("speed", "自訂速度", crate::studio_speed::shot_dialog());
    stack!("align", "對齊版本", crate::studio_align::shot_dialog());
    stack!("batch", "批次轉換", crate::studio_batch::shot_dialog());
    stack!("about", "關於", crate::studio_help::shot_about());
    stack!("help", "說明", crate::studio_help::shot_shortcuts());
    stack!("validation", "驗證", crate::studio_validation::shot_panel());
    stack!(
        "workspace",
        "管理工作區配置",
        crate::studio_workspace::shot_manage()
    );
    // 不填內容的：只驗開、關、回到主視窗
    stack!(
        "crossreading",
        "（不填內容）",
        crate::StudioCrossReadingDialog::new()
    );
    stack!("find", "（不填內容）", crate::StudioFindDialog::new());
    stack!("goto", "（不填內容）", crate::StudioGotoDialog::new());
    stack!(
        "licenses",
        "（不填內容）",
        crate::StudioLicensesWindow::new()
    );
    stack!("impact", "（不填內容）", crate::StudioImpactDialog::new());
    stack!(
        "kanaline",
        "（不填內容）",
        crate::StudioKanaLineDialog::new()
    );
    stack!("meta", "（不填內容）", crate::StudioMetaDialog::new());
    stack!("offset", "（不填內容）", crate::StudioOffsetDialog::new());
    stack!("options", "（不填內容）", crate::StudioOptionsDialog::new());
    stack!("plugins", "（不填內容）", crate::StudioPluginsDialog::new());
    stack!(
        "profiles",
        "（不填內容）",
        crate::StudioProfilesDialog::new()
    );
    stack!("recog", "（不填內容）", crate::StudioRecogDialog::new());
    stack!("roles", "（不填內容）", crate::StudioRolesDialog::new());
    stack!(
        "recovery",
        "（不填內容）",
        crate::StudioRecoveryDialog::new()
    );
    stack!("reopen", "（不填內容）", crate::StudioReopenDialog::new());
    stack!("ruby", "（不填內容）", crate::StudioRubyDialog::new());
    stack!(
        "shortcuts",
        "（不填內容）",
        crate::StudioShortcutsDialog::new()
    );
    stack!("singers", "（不填內容）", crate::StudioSingersDialog::new());
    stack!(
        "singer-edit",
        "（不填內容）",
        crate::StudioSingerEditDialog::new()
    );
    stack!("source", "（不填內容）", crate::StudioSourceAsk::new());
    stack!("split", "（不填內容）", crate::StudioSplitDialog::new());
    stack!("textpanel", "（不填內容）", crate::StudioTextPanel::new());
    stack!("pair", "（不填內容）", crate::StudioPairDialog::new());
    stack!(
        "track-delete",
        "（不填內容）",
        crate::StudioTrackDeleteDialog::new()
    );
    stack!("track", "（不填內容）", crate::StudioTrackDialog::new());
    stack!(
        "transform",
        "（不填內容）",
        crate::StudioTransformDialog::new()
    );
    stack!("name", "（不填內容）", crate::StudioNameDialog::new());
    println!("Android 疊圖：{n} 個對話框");
    ws::single_window(false);
}

pub fn run(out: &Path) -> (usize, Vec<String>) {
    let opened = std::env::current_dir().ok().and_then(|cwd| {
        karastella_core::sandbox::Sandbox::open(&cwd, &karastella_core::sandbox::Policy::default())
            .ok()
            .map(|sb| (cwd, sb))
    });
    let Some((cwd, sb)) = opened else {
        println!("開不了沙箱（目前的資料夾不能寫）");
        return (0, vec!["沒有輸出".to_string()]);
    };
    let out = Out {
        sb,
        dir: cwd.join(out),
    };
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    if slint::platform::set_platform(Box::new(ShotPlatform {
        window: window.clone(),
    }))
    .is_err()
    {
        println!("平台已經設過了（一個行程只能畫一次）");
        return (0, Vec::new());
    }
    // 程式附的明體包（開發版是 target/fontpack/mincho）：和正式版一樣的預設字型，畫任何東西之前註冊
    let fonts = crate::register_font_folders(None);
    println!("出圖註冊的字型：{}", fonts.join("、"));
    let mut shots = Vec::new();
    let mut android_failed: Vec<String> = Vec::new();
    // 第一個畫面建好之後才能選語言（select_language 的前提）
    let warm = crate::LyricsView::new().ok();
    // 程式裡查翻譯（設定的標籤）經這個畫面的字串表（和 i18n 測試一樣）
    if let Some(w) = &warm {
        crate::use_for_tr(w);
    }
    for (lang, code) in LANGS {
        let dir: PathBuf = out.dir.join(format!("config-{code}"));
        let cfg = sample_config(lang);
        if let Err(e) = out.write(&format!("config-{code}/karastella.toml"), cfg.as_bytes()) {
            println!("寫不出樣本設定：{e}");
        }
        let layer = karastella_core::settings::parse_global(cfg.as_bytes()).layer;
        crate::select_language(Some(&layer));
        // Slint 內建文字框的右鍵選單（剪下、複製…）要翻成這個語言（英文介面才是英文）
        if let Some(w) = &warm {
            use slint::Model;
            let got: Vec<String> = w
                .global::<crate::Tr>()
                .get_std_widgets()
                .iter()
                .map(|s| s.to_string())
                .collect();
            println!("文字框右鍵選單（{code}）：{}", got.join("、"));
            let english = got.iter().all(|s| s.is_ascii());
            assert_eq!(
                english,
                *code == "en",
                "文字框右鍵選單的語言不對（{code}）：{got:?}"
            );
        }
        // 中文另畫一張平板大小（1280×800；docs/design/tablet-adaptation.md 的設定樣稿）
        let mut sizes: Vec<(u32, u32)> = SETTINGS_SIZES.to_vec();
        if *code == "zh" {
            sizes.push((1280, 800));
        }
        let mut combos: Vec<(u32, u32, bool)> = sizes.iter().map(|&(w, h)| (w, h, false)).collect();
        if *code == "zh" {
            combos.push((1280, 800, true));
        }
        // 字型管理庫（font-library §3；清單是這台電腦的字型，選到第一列）
        crate::fontlibrary::read_system()();
        if let Ok(d) = crate::fontlibrary_dialog::new(crate::fontlibrary_dialog::Host {
            dir: dir.clone(),
            layer: Box::new(karastella_core::settings::Layer::default),
            changed: Box::new(|| {}),
        }) {
            let (w, h) = (1000, 640);
            window.set_size(slint::PhysicalSize::new(w, h));
            let _ = d.dlg.show();
            for tab in 0..2 {
                d.dlg.set_tab(tab);
                let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                save(
                    &out,
                    &mut shots,
                    &format!("font-library-{code}-{tab}"),
                    format!("字型管理庫 第 {} 個分頁（{lang}）", tab + 1),
                    w,
                    h,
                    &rgb,
                );
            }
            // 疊在電視的主視窗上（960×540）：右邊的預覽與按鈕都要在畫面裡
            {
                use crate::window_stack::Hosted;
                let (w, h) = (960, 540);
                window.set_size(slint::PhysicalSize::new(w, h));
                d.dlg.global::<crate::Kit>().set_touch(true);
                d.dlg.stack_layer(Some(crate::window_stack::Layer {
                    backdrop: slint::Image::default(),
                    width: 1000.0,
                    height: 640.0,
                }));
                d.dlg.set_tab(0);
                let rgb = grab(&window, w, h, [0x20, 0x20, 0x20]);
                save(
                    &out,
                    &mut shots,
                    &format!("font-library-{code}-tv"),
                    format!("字型管理庫 電視的寬度（{lang}）"),
                    w,
                    h,
                    &rgb,
                );
            }
            let _ = d.dlg.hide();
        }
        for &(w, h, touch) in &combos {
            window.set_size(slint::PhysicalSize::new(w, h));
            let Ok(ui) = crate::settings_ui::SettingsUi::open(dir.clone()) else {
                println!("建不了設定畫面");
                continue;
            };
            ui.set_touch(touch);
            let t = if touch { "-touch" } else { "" };
            for page in 0..ui.page_count() {
                ui.show_page(page as i32);
                let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                save(
                    &out,
                    &mut shots,
                    &format!("settings-{code}-{w}x{h}{t}-p{page:02}"),
                    format!("設定 第 {} 頁（{lang}，{w}×{h}{t}）", page + 1),
                    w,
                    h,
                    &rgb,
                );
            }
            // 「字型與語系」頁展開「文字系統 → 字型」
            ui.show_page(1);
            ui.expand_fonts();
            let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                &format!("settings-{code}-{w}x{h}{t}-p01-fonts"),
                format!("設定 第 2 頁展開字型表（{lang}，{w}×{h}{t}）"),
                w,
                h,
                &rgb,
            );
            // 按著 Alt：按得到的欄位的字母加底線（PV-443）；一般大小畫第一頁
            if !touch && (w, h) == SETTINGS_SIZES[0] {
                use slint::ComponentHandle;
                let alt: slint::SharedString = slint::platform::Key::Alt.into();
                ui.show_page(0);
                ui.window()
                    .window()
                    .dispatch_event(slint::platform::WindowEvent::KeyPressed { text: alt.clone() });
                let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                save(
                    &out,
                    &mut shots,
                    &format!("settings-{code}-{w}x{h}-p00-alt"),
                    format!("設定 第 1 頁按著 Alt（{lang}，{w}×{h}）"),
                    w,
                    h,
                    &rgb,
                );
                ui.window()
                    .window()
                    .dispatch_event(slint::platform::WindowEvent::KeyReleased { text: alt });
            }
            ui.hide();
        }
        // 藍圖：Studio「編輯獨立外觀…」（設定視窗擺成預覽外觀的樣子；和 Qt 版同大小並排）
        // 1000×900：同一列的欄名不折行、演唱者顏色表放得下（Studio 總覽 #10）
        if *code == "zh" {
            let (w, h) = (1000, 900);
            window.set_size(slint::PhysicalSize::new(w, h));
            if let Ok(ui) = crate::settings_ui::SettingsUi::open(dir.clone()) {
                ui.blueprint_preview_look();
                for page in 0..ui.page_count() {
                    ui.show_page(page as i32);
                    let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                    save(
                        &out,
                        &mut shots,
                        &format!("bp-preview-look-p{page:02}"),
                        format!("藍圖：編輯獨立外觀 第 {} 頁", page + 1),
                        w,
                        h,
                        &rgb,
                    );
                }
                ui.hide();
            }
        }
        if let Ok(p) = crate::panel::Panel::new(true) {
            // 樣本的狀態：連著一個播放器、有歌詞（來源 ▾ 勾著它；改選歌詞、在編輯器開啟能按）
            p.update(
                &[
                    crate::tc("Lyrics", "", "來源：{0}（已連線；自動）")
                        .replace("{0}", "foobar2000"),
                    "Sample Song".to_string(),
                ],
                true,
                false,
                &(true, "ruby".to_string(), 100),
                30,
            );
            let item = |id: &str, text: String, checked: bool| crate::tray::DynItem {
                id: id.to_string(),
                text,
                checked,
                enabled: true,
            };
            p.set_extra(
                &[
                    item(
                        "lyrics.source:auto",
                        crate::tc("LyricsMenu", "", "自動（最近開始播放或換曲的播放器）"),
                        false,
                    ),
                    item("lyrics.source:foobar2000", "foobar2000".to_string(), true),
                ],
                true,
                true,
            );
            let (w, h) = (640, 440);
            window.set_size(slint::PhysicalSize::new(w, h));
            p.show();
            let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                &format!("panel-{code}"),
                format!("控制面板（{lang}）"),
                w,
                h,
                &rgb,
            );
            p.hide();
            // 拉高的控制面板：元件不跟著被拉長
            let (w, h) = (780, 860);
            window.set_size(slint::PhysicalSize::new(w, h));
            p.show();
            let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                &format!("panel-{code}-tall"),
                format!("控制面板拉高（{lang}）"),
                w,
                h,
                &rgb,
            );
            p.hide();
        }
        if let Ok(n) = crate::Notice::new() {
            n.set_message(
                crate::tc(
                    "LyricsPanel",
                    "",
                    "控制面板已隱藏，桌面歌詞仍在執行中。若要再次顯示，請重新啟動桌面歌詞，或按一下系統匣圖示的「顯示控制面板」。若要結束，請按一下「結束桌面歌詞」。",
                )
                .into(),
            );
            n.set_ok_text(crate::tc("LyricsSettings", "", "確定").into());
            let (w, h) = (660, 750);
            window.set_size(slint::PhysicalSize::new(w, h));
            let _ = n.show();
            let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                &format!("notice-{code}-tall"),
                format!("收起來的說明拉高（{lang}）"),
                w,
                h,
                &rgb,
            );
            let _ = n.hide();
        }
        // 改選歌詞的小視窗（系統匣「改選歌詞…」）：樣本的候選（路徑是假的）
        if let Ok(c) = crate::ChooseLyrics::new() {
            let tr = |s: &str| crate::tc("Lyrics", "", s);
            c.set_window_title(tr("改選歌詞").into());
            c.set_prompt(tr("此歌曲使用的歌詞：").into());
            let items: Vec<slint::SharedString> = vec![
                format!("{}：D:\\Music\\Sample\\01 Song.lrc", tr("音檔旁")).into(),
                format!(
                    "{}：D:\\Lyrics\\Artist - Song.lrc{}",
                    tr("歌詞資料夾"),
                    tr("（模糊比對）")
                )
                .into(),
            ];
            c.set_items(slint::ModelRc::new(slint::VecModel::from(items)));
            c.set_ok_text(crate::tc("LyricsSettings", "", "確定").into());
            c.set_cancel_text(crate::tc("LyricsSettings", "", "取消").into());
            let (w, h) = (700, 200);
            window.set_size(slint::PhysicalSize::new(w, h));
            let _ = c.show();
            let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                &format!("choose-{code}"),
                format!("改選歌詞（{lang}）"),
                w,
                h,
                &rgb,
            );
            let _ = c.hide();
        }
        // Studio 的匯出對話框（樣本的檔名與摘要；收合與展開「格式細節」各一張）
        if let Ok(d) = crate::StudioExportDialog::new() {
            crate::studio_export::dialog_texts(&d);
            let vm = |v: Vec<&str>| {
                slint::ModelRc::new(slint::VecModel::from(
                    v.into_iter()
                        .map(slint::SharedString::from)
                        .collect::<Vec<_>>(),
                ))
            };
            d.set_path("D:\\Karastella\\01 Song.lrc".into());
            d.set_encodings(vm(vec!["utf-8", "shift_jis", "big5"]));
            d.set_tracks_enabled(true);
            d.set_decimals_enabled(true);
            d.set_guard_enabled(true);
            let (c, dt) = crate::studio_export::extra_rows(
                "a2",
                false,
                ("ruby", "inline"),
                &std::collections::BTreeMap::new(),
            );
            d.set_extras_content(slint::ModelRc::new(slint::VecModel::from(c)));
            d.set_extras_details(slint::ModelRc::new(slint::VecModel::from(dt)));
            d.set_can_export(true);
            d.set_summary(crate::tc("Export", "", "沒有會失去的資訊。").into());
            for (open, tag) in [(false, ""), (true, "-open")] {
                d.set_details_open(open);
                // 展開的那一張畫高一點：格式細節的每一欄一次看得到（Studio 總覽 #12）
                let (w, h) = (640, if open { 1180 } else { 720 });
                window.set_size(slint::PhysicalSize::new(w, h));
                let _ = d.show();
                let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                save(
                    &out,
                    &mut shots,
                    &format!("export-{code}{tag}"),
                    format!(
                        "匯出歌詞{}（{lang}）",
                        if open { "（格式細節展開）" } else { "" }
                    ),
                    w,
                    h,
                    &rgb,
                );
                let _ = d.hide();
            }
        }
        // 藍圖：打點時自動補停留字元的說明（和 Qt 版 autofill_intro.py 並排）
        if let Ok(d) = crate::studio_autofill::shot() {
            let (w, h) = (620, 470);
            window.set_size(slint::PhysicalSize::new(w, h));
            let _ = d.show();
            let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                &format!("autofill-{code}"),
                format!("藍圖：打點時自動補停留字元的說明（{lang}）"),
                w,
                h,
                &rgb,
            );
            // 按住 Alt：英文的字母在字裡、畫不出底線，改在角上標字母（中日文的「(T)」本來就寫出來）
            d.window()
                .dispatch_event(slint::platform::WindowEvent::KeyPressed {
                    text: slint::platform::Key::Alt.into(),
                });
            let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                &format!("autofill-{code}-alt"),
                format!("打點時自動補停留字元的說明：按住 Alt（{lang}）"),
                w,
                h,
                &rgb,
            );
            d.window()
                .dispatch_event(slint::platform::WindowEvent::KeyReleased {
                    text: slint::platform::Key::Alt.into(),
                });
            let _ = d.hide();
        }
        // 桌面歌詞的關於（系統匣「關於」）：名稱與版本、Slint 的標示、第三方授權／隱私說明／關閉
        if let Ok(a) = crate::about::lyrics_window() {
            let w = 440;
            window.set_size(slint::PhysicalSize::new(w, 400));
            let _ = a.show();
            let h = a.get_fit_height().ceil() as u32;
            window.set_size(slint::PhysicalSize::new(w, h));
            let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                &format!("lyrics-about-{code}"),
                format!("桌面歌詞的關於（{lang}）"),
                w,
                h,
                &rgb,
            );
            let _ = a.hide();
        }
        // Studio 的尋找、取代、移至（一開始的樣子；和 Qt 版並排）
        for (replace, tag) in [(false, "find"), (true, "replace")] {
            if let Ok(d) = crate::StudioFindDialog::new() {
                crate::studio_find::texts(&d, replace);
                let (w, h) = (520, if replace { 300 } else { 240 });
                window.set_size(slint::PhysicalSize::new(w, h));
                let _ = d.show();
                let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                save(
                    &out,
                    &mut shots,
                    &format!("{tag}-{code}"),
                    format!("{}（{lang}）", if replace { "取代" } else { "尋找" }),
                    w,
                    h,
                    &rgb,
                );
                let _ = d.hide();
            }
        }
        if let Ok(d) = crate::StudioGotoDialog::new() {
            crate::studio_find::goto_texts(&d);
            let (w, h) = (420, 200);
            window.set_size(slint::PhysicalSize::new(w, h));
            let _ = d.show();
            let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                &format!("goto-{code}"),
                format!("移至（{lang}）"),
                w,
                h,
                &rgb,
            );
            let _ = d.hide();
        }
        // Studio 的延遲校正對話框（一開始的樣子）
        if let Ok(d) = crate::StudioCalibrationDialog::new() {
            crate::calibration::dialog_texts(&d);
            let (w, h) = (560, 320);
            window.set_size(slint::PhysicalSize::new(w, h));
            let _ = d.show();
            let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                &format!("calibration-{code}"),
                format!("延遲校正（{lang}）"),
                w,
                h,
                &rgb,
            );
            let _ = d.hide();
        }
        // Studio 的主視窗（傳輸列的向量圖示、狀態列擱置的警示圖示；歌詞表是空的）
        // 右欄的預覽要活到畫完
        let mut preview_keep: Option<crate::studio_preview::Preview> = None;
        let mut props_keep = None;
        if let Ok(st) = crate::StudioWindow::new() {
            let (w, h) = (1440u32, 900u32);
            let tr = st.global::<crate::StudioTransport>();
            tr.set_has_audio(true);
            tr.set_duration_ms(240_000.0);
            tr.set_position_ms(61_500.0);
            tr.set_time_text("01:01.500 / 04:00.000".into());
            tr.set_audio_text("01 Song.flac".into());
            // 傳輸列照藍圖（§11 第 6 版）：說明、速度、打點模式開著、對象＝逐字、音量 80
            let name = crate::studio_shortcuts::name_of;
            let short = |id: &str| {
                let n = name(id);
                let cut = n.find('（').or_else(|| n.find(" (")).unwrap_or(n.len());
                n[..cut].trim().to_string()
            };
            let ss = |v: Vec<String>| {
                slint::ModelRc::new(slint::VecModel::from(
                    v.into_iter()
                        .map(slint::SharedString::from)
                        .collect::<Vec<_>>(),
                ))
            };
            let mut labels: Vec<String> = [
                "開頭",
                "−{0} 秒",
                "播放／暫停",
                "停止",
                "+{0} 秒",
                "速度（{0} 降一級、{1} 升一級）",
                "A-B 循環",
            ]
            .iter()
            .enumerate()
            .map(|(i, x)| {
                let args: &[&str] = if i == 5 { &["-", "="] } else { &["3"] };
                crate::tf("Transport", x, args)
            })
            .collect();
            labels.push(name("tag.tapMode"));
            labels.push(crate::tc("Transport", "", "音量"));
            labels.push(name("play.volume.mute"));
            tr.set_labels(ss(labels));
            tr.set_speed_text(name("play.speed.100").into());
            tr.set_tap_enabled(true);
            tr.set_tap_on(true);
            tr.set_targets(ss([
                "tag.target.line",
                "tag.target.word",
                "tag.target.reading",
                "tag.target.kana",
            ]
            .iter()
            .map(|id| short(id))
            .collect()));
            tr.set_target(1);
            tr.set_volume(80);
            // 歌詞表：和藍圖、Qt 版同一份合成樣本；選到第 2 行、播放位置 3.12 秒
            let sample = concat!(
                "[ti:藍圖樣本]\n",
                "[00:00.50]<00:00.50>朝<00:00.80>の<00:01.00>光<00:01.40>が<00:01.60>窓<00:01.90>に<00:02.10>届<00:02.40>く<00:02.70>\n",
                "[00:00.50]晨光照到窗邊\n",
                "[00:03.00]<00:03.00>静<00:03.30>か<00:03.50>な<00:03.70>部屋<00:04.10>で<00:04.40>\n",
                "[00:03.00]在安靜的房間裡\n",
                "[00:05.00]<00:05.00>白<00:05.30>い<00:05.50>紙<00:05.80>に<00:06.00>線<00:06.30>を<00:06.50>引<00:06.80>く<00:07.10>\n",
                "[00:05.00]在白紙上畫線\n",
                "[00:07.50]明日の予定を書き出して\n",
                "[00:07.50]寫下明天的計畫\n",
                "@Ruby1=朝,あさ\n@Ruby2=光,ひかり\n@Ruby3=窓,まど\n@Ruby4=届,とど\n@Ruby5=静,しず\n@Ruby6=部屋,へや\n",
                "@Ruby7=白,しろ\n@Ruby8=紙,かみ\n@Ruby9=線,せん\n@Ruby10=引,ひ\n",
            );
            if out.write("blueprint-sample.lrc", sample.as_bytes()).is_ok()
                && let Ok(mut s) =
                    crate::studio_table::open(&out.dir.join("blueprint-sample.lrc"), None, None)
            {
                // 選到第 2 行的「か」
                let second = s
                    .document()
                    .main_track()
                    .and_then(|x| x.lines.get(1).map(|l| (x.id, l.id)));
                if let Some((t, l)) = second {
                    use karastella_core::edit::selection::{Selection, Station};
                    s.select(Selection::at(t, l, Station::Unit(1)));
                }
                let tb = st.global::<crate::StudioTable>();
                tb.set_rows(crate::studio_table::rows(&s));
                tb.set_selected_row(2);
                tb.set_current_row(2);
                tr.set_position_ms(3120.0);
                tr.set_time_text("00:03.120 / 04:24.441".into());
                tr.set_audio_text("藍圖樣本.flac".into());
                // 右欄：預覽（和桌面歌詞同一套畫法，播放位置 3.12 秒）與屬性頁（選到第 2 行的「か」）
                let pv = crate::studio_preview::Preview::embedded(&st, None);
                pv.set_session(&s, Some(264_441), None);
                pv.seek(3120.0);
                preview_keep = Some(pv);
                // 時間軸（1 秒＝168 px、從 0 秒；縮放列；播放頭 3.12 秒）
                let view = crate::studio_timeline::View {
                    start_ms: 0.0,
                    mpp: 1000.0 / 168.0,
                };
                let width = f64::from(w) - 16.0 - 88.0;
                let (blocks, rows) = crate::studio_timeline::blocks(
                    &s,
                    &view,
                    width,
                    Some(264_441),
                    crate::studio_timeline::Lanes::ALL,
                );
                let g = st.global::<crate::StudioTimeline>();
                g.set_rows(i32::try_from(rows).unwrap_or(1));
                let fonts = crate::studio_table::track_families(s.document());
                g.set_blocks(slint::ModelRc::new(slint::VecModel::from(
                    blocks
                        .into_iter()
                        .map(|b| crate::studio_timeline::to_ui(b, &fonts))
                        .collect::<Vec<_>>(),
                )));
                g.set_ticks(slint::ModelRc::new(slint::VecModel::from(
                    crate::studio_timeline::ticks(&view, width)
                        .into_iter()
                        .map(|(x, label)| crate::StudioTick {
                            x: x as f32,
                            label: label.into(),
                        })
                        .collect::<Vec<_>>(),
                )));
                g.set_lane_names(ss(crate::studio_timeline::lane_names(
                    &s,
                    Some(264_441),
                    crate::studio_timeline::Lanes::ALL,
                )));
                g.set_range_text(crate::studio_timeline::range_text(&view, width).into());
                let tt = |x: &str| crate::tc("Timeline", "", x);
                g.set_wave_name(tt("波形").into());
                g.set_zoom_texts(ss(vec![tt("整首"), tt("選取")]));
                g.set_zoom_pos(crate::studio_timeline::slider_of(
                    view.mpp,
                    crate::studio_timeline::mpp_range(width, Some(264_441.0)),
                ) as f32);
                g.set_follow_text(tt("跟隨：{0}").replace("{0}", &tt("翻頁")).into());
                g.set_playhead(view.x_of(3120.0) as f32);
                g.set_wave(sample_wave(&view, width));
                // 提示列與狀態列
                st.set_prompt(crate::studio_table::summary_text(&s).into());
                let dt = |x: &str| crate::tc("Document", "", x);
                st.set_prompt_labels(ss(vec![dt("檢視…"), dt("還原"), dt("角色不對？")]));
                st.set_prompt_ids(ss(vec![
                    "tools.conventions.openResults".into(),
                    "tools.conventions.revert".into(),
                    "tools.conventions.roles".into(),
                ]));
                st.set_status_project("藍圖樣本.lrc ●".into());
                st.set_status_workdir(
                    crate::tc("Studio", "", "工作目錄：{0}")
                        .replace("{0}", "Karastella")
                        .into(),
                );
                st.set_output_text("A2".into());
                // 輸出裝置欄：藍圖的樣子（出圖不開音訊裝置；文字照 Studio 組字的同一句）
                st.set_status_device(
                    crate::tc("Calibration", "", "{0}（校正 {1} ms）")
                        .replace("{0}", "藍牙喇叭")
                        .replace("{1}", "−42")
                        .into(),
                );
                st.set_validation_count("錯 0／警 2".into());
                st.set_status_table(
                    crate::tc("ViewPrefs", "", "表 {0}%")
                        .replace("{0}", "100")
                        .into(),
                );
                st.set_status(
                    crate::tc("Panels", "", "第 {0} 行第 {1} 個單位「{2}」")
                        .replace("{0}", "2")
                        .replace("{1}", "2")
                        .replace("{2}", "か")
                        .into(),
                );
                let name = crate::studio_shortcuts::name_of;
                st.set_pv_title(name("view.panel.preview").into());
                st.set_side_tabs(ss([
                    "view.panel.properties",
                    "view.panel.reading",
                    "view.panel.translation",
                    "view.panel.validation",
                ]
                .iter()
                .map(|id| name(id))
                .collect()));
                let props = st.global::<crate::StudioProps>();
                crate::studio_props::texts(&props);
                let now = crate::studio_props::of(&s);
                crate::studio_props::fill(&props, &now, "", true, "");
                props_keep = Some(now);
            }
            // 打點狀態：中文、日文是打點中，英文、韓文是擱置（字最長，順便看放不放得下、警示記號畫得對不對）
            let paused = matches!(*code, "en" | "ko");
            st.set_tap_warn(paused);
            st.set_tap_state(
                if paused {
                    crate::tc("TapTablet", "", "打點已擱置：按一下歌詞表即可繼續")
                } else {
                    crate::tc("Tapping", "", "打點中／輸入法已關閉")
                }
                .into(),
            );
            window.set_size(slint::PhysicalSize::new(w, h));
            let _ = st.show();
            let rgb = grab_settled(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                &format!("studio-{code}"),
                format!("Studio 主視窗（{lang}）"),
                w,
                h,
                &rgb,
            );
            // 深色（檢視 ▸ 外觀；look.rs 改的是整個行程那一份深淺色）：只畫中文，和 Qt 版 look_shot.py 並排（完成後和藍圖對照）；
            // 畫完放回「不指定」，後面的圖照舊
            if *code == "zh" {
                use slint::language::ColorScheme;
                use slint::private_unstable_api::re_exports::WindowInner;
                let ctx = WindowInner::from_pub(st.window()).context();
                ctx.set_color_scheme(ColorScheme::Dark);
                let rgb = grab_settled(&window, w, h, [0x20, 0x20, 0x20]);
                save(
                    &out,
                    &mut shots,
                    "studio-dark-zh",
                    "Studio 主視窗（深色）".into(),
                    w,
                    h,
                    &rgb,
                );
                ctx.set_color_scheme(ColorScheme::Unknown);
            }
            // 音檔遺失、音訊載入失敗、還沒有歌詞、開檔失敗（藍圖 -missing、-loadfail、-empty、-openfail）；畫完放回原樣
            if *code == "zh" {
                let tb = st.global::<crate::StudioTable>();
                let tl = st.global::<crate::StudioTimeline>();
                let pr = st.global::<crate::StudioProps>();
                let tt = |x: &str| crate::tc("Timeline", "", x);
                let (rows0, blocks0, wave0, head0, lanes0) = (
                    tb.get_rows(),
                    tl.get_blocks(),
                    tl.get_wave(),
                    tl.get_playhead(),
                    tl.get_rows(),
                );
                let (audio0, time0, prompt0, pv0) = (
                    tr.get_audio_text(),
                    tr.get_time_text(),
                    st.get_prompt(),
                    st.get_pv_rows(),
                );
                let (tap0, state0, warn0) =
                    (tr.get_tap_on(), st.get_tap_state(), st.get_tap_warn());
                tr.set_tap_on(false);
                st.set_tap_state("".into());
                st.set_tap_warn(false);
                tr.set_has_audio(false);
                tr.set_time_text(crate::tc("Transport", "", "--:--.--- / --:--.---").into());
                tl.set_wave(slint::Image::default());
                tl.set_playhead(-1.0);
                let mut shot = |name: &str, what: &str| {
                    let rgb = grab_settled(&window, w, h, [0xf3, 0xf3, 0xf3]);
                    save(&out, &mut shots, name, what.into(), w, h, &rgb);
                };
                let file = "藍圖樣本.flac";
                let why = |code: &str, path: &str| {
                    let mut args = std::collections::BTreeMap::new();
                    args.insert(
                        "path".to_string(),
                        karastella_core::diag::ArgValue::Str(path.into()),
                    );
                    crate::codes::code_text(code, &args)
                };
                tr.set_audio_text(crate::tf("Transport", "音檔遺失：{0}", &[file]).into());
                tl.set_fail_title(tt("音檔遺失：{0}").replace("{0}", file).into());
                tl.set_fail_detail(
                    crate::tf(
                        "TapTablet",
                        "專案記錄的位置：{0}。若檔案已移動或重新命名，請重新定位；程式會確認是否為同一個檔案。",
                        &["D:\\Music\\藍圖樣本.flac"],
                    )
                    .into(),
                );
                tl.set_fail_buttons(ss(vec![tt("重新定位音訊…")]));
                shot("studio-missing", "Studio 主視窗（音檔遺失）");
                tr.set_audio_text(crate::tf("Transport", "{0}（無法播放）", &[file]).into());
                tl.set_fail_title(tt("音訊載入失敗：{0}").replace("{0}", file).into());
                tl.set_fail_detail(why("audio.decode_failed", "D:\\Music\\藍圖樣本.flac").into());
                tl.set_fail_buttons(ss(vec![tt("重試"), name("file.loadAudio")]));
                shot("studio-loadfail", "Studio 主視窗（音訊載入失敗）");
                // 還沒有歌詞
                tl.set_fail_title("".into());
                tl.set_note(tt("尚未載入音訊（Ctrl+Shift+O）").into());
                tr.set_audio_text(
                    crate::tc("Transport", "", "尚未載入音訊（Ctrl+Shift+O）").into(),
                );
                tb.set_rows(slint::ModelRc::default());
                tl.set_blocks(slint::ModelRc::default());
                tl.set_rows(1);
                st.set_prompt("".into());
                st.set_pv_rows(slint::ModelRc::default());
                st.set_empty_text(
                    crate::tc(
                        "LyricsTable",
                        "",
                        "開啟檔案（Ctrl+O）、貼上歌詞文字（Ctrl+V），或新增專案（Ctrl+N）。",
                    )
                    .into(),
                );
                let none = crate::studio_props::Props {
                    place: crate::tc("Panels", "", "未選取：專案資訊"),
                    ..crate::studio_props::Props::default()
                };
                crate::studio_props::fill(
                    &pr,
                    &none,
                    &crate::tc("Panels", "", "音檔：尚未載入"),
                    false,
                    "",
                );
                // 沒有文件：打點模式不能按，狀態列沒有檔名、輸出、診斷
                let (status0, project0, out0, count0) = (
                    st.get_status(),
                    st.get_status_project(),
                    st.get_output_text(),
                    st.get_validation_count(),
                );
                tr.set_tap_enabled(false);
                st.set_status("".into());
                st.set_status_project("—".into());
                st.set_output_text("".into());
                st.set_validation_count("".into());
                shot("studio-empty", "Studio 主視窗（還沒有歌詞）");
                st.set_open_fail_title(
                    crate::tf("TapTablet", "無法開啟：{0}", &["藍圖樣本.lrc"]).into(),
                );
                st.set_open_fail_detail(
                    format!(
                        "{}\nD:\\Lyrics\\藍圖樣本.lrc",
                        why("io.locked", "D:\\Lyrics\\藍圖樣本.lrc")
                    )
                    .into(),
                );
                // 讀不了檔只能重試；讀得到、看不懂時另有「指定編碼…」「指定格式…」
                st.set_open_fail_buttons(ss(vec![crate::plain(&crate::tc(
                    "Document",
                    "",
                    "重試(&R)",
                ))]));
                shot("studio-openfail", "Studio 主視窗（開檔失敗）");
                // 放回原樣
                st.set_open_fail_title("".into());
                st.set_empty_text("".into());
                tr.set_tap_enabled(true);
                st.set_status(status0);
                st.set_status_project(project0);
                st.set_output_text(out0);
                st.set_validation_count(count0);
                tl.set_note("".into());
                tb.set_rows(rows0);
                tl.set_blocks(blocks0);
                tl.set_wave(wave0);
                tl.set_playhead(head0);
                tl.set_rows(lanes0);
                tr.set_audio_text(audio0);
                tr.set_time_text(time0);
                tr.set_has_audio(true);
                tr.set_tap_on(tap0);
                st.set_tap_state(state0);
                st.set_tap_warn(warn0);
                st.set_prompt(prompt0);
                st.set_pv_rows(pv0);
                if let Some(p) = &props_keep {
                    crate::studio_props::fill(&pr, p, "", true, "");
                }
            }
            // 原始碼模式（source-mode §4）：上色、目前那一行、有問題的行；淺色與深色各一張，畫完放回原樣
            if *code == "zh" {
                use slint::language::ColorScheme;
                use slint::private_unstable_api::re_exports::WindowInner;
                // 和歌詞表、時間軸同一份樣本；第 9 行的時間故意寫壞（標底色）、第 8 行有演唱者前綴
                let text = "[ti:藍圖樣本]\n\
                    [00:00.50]<00:00.50>朝<00:00.80>の<00:01.00>光<00:01.40>が<00:01.60>窓<00:01.90>に<00:02.10>届<00:02.40>く<00:02.70>\n\
                    [00:00.50]晨光照到窗邊\n\
                    [00:03.00]<00:03.00>静<00:03.30>か<00:03.50>な<00:03.70>部屋<00:04.10>で<00:04.40>\n\
                    [00:03.00]在安靜的房間裡\n\
                    [00:05.00]<00:05.00>白<00:05.30>い<00:05.50>紙<00:05.80>に<00:06.00>線<00:06.30>を<00:06.50>引<00:06.80>く<00:07.10>\n\
                    [00:05.00]在白紙上畫線\n\
                    [00:07.50]獨唱：明日の予定を書き出して\n\
                    [00:07.5x]寫下明天的計畫\n\
                    @Ruby1=朝,あさ\n@Ruby2=光,ひかり\n@Ruby3=窓,まど\n@Ruby4=届,とど\n";
                let view = crate::studio_source::View::new(&st);
                let bar = crate::studio_source::bar_text("a2", (0, 0, 1), &[]);
                // 原始碼模式不能打點，提示列也已經收起來
                let (tap0, state0, warn0, prompt0, status0) = (
                    tr.get_tap_on(),
                    st.get_tap_state(),
                    st.get_tap_warn(),
                    st.get_prompt(),
                    st.get_status(),
                );
                tr.set_tap_on(false);
                st.set_tap_state("".into());
                st.set_tap_warn(false);
                st.set_prompt("".into());
                st.set_status("".into());
                view.open(text);
                st.set_source_text(text.into());
                st.set_source_bar(bar.into());
                st.set_source_mode(true);
                let _ = grab_settled(&window, w, h, [0xf3, 0xf3, 0xf3]);
                view.set_problems(vec![8]);
                view.follow(Some(3120.0));
                let rgb = grab_settled(&window, w, h, [0xf3, 0xf3, 0xf3]);
                let what = "Studio 主視窗（原始碼模式）";
                save(&out, &mut shots, "studio-source", what.into(), w, h, &rgb);
                let ctx = WindowInner::from_pub(st.window()).context();
                ctx.set_color_scheme(ColorScheme::Dark);
                let _ = grab_settled(&window, w, h, [0x20, 0x20, 0x20]);
                let rgb = grab_settled(&window, w, h, [0x20, 0x20, 0x20]);
                let what = "Studio 主視窗（原始碼模式，深色）";
                save(
                    &out,
                    &mut shots,
                    "studio-source-dark",
                    what.into(),
                    w,
                    h,
                    &rgb,
                );
                ctx.set_color_scheme(ColorScheme::Unknown);
                view.close();
                st.set_source_mode(false);
                st.set_source_text("".into());
                tr.set_tap_on(tap0);
                st.set_tap_state(state0);
                st.set_tap_warn(warn0);
                st.set_prompt(prompt0);
                st.set_status(status0);
            }
            // 藍圖（讀音自動推測，docs/design/auto-reading.md §2.1）：開檔後提示列問一句；畫完放回原樣
            if *code == "zh" {
                let (p0, l0, i0) = (st.get_prompt(), st.get_prompt_labels(), st.get_prompt_ids());
                st.set_prompt(
                    "這首歌有 1 行日文尚未標注讀音。要自動推測嗎？（推測結果經您確認後才會套用）"
                        .into(),
                );
                st.set_prompt_labels(ss(vec!["自動推測讀音…".into(), "此曲不使用".into()]));
                st.set_prompt_ids(ss(vec![
                    "lyric.reading.autoGuess".into(),
                    "prompt.dismiss".into(),
                ]));
                let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                save(
                    &out,
                    &mut shots,
                    "bp-auto-reading-prompt",
                    "藍圖：自動推測讀音（提示列）".into(),
                    w,
                    h,
                    &rgb,
                );
                st.set_prompt(p0);
                st.set_prompt_labels(l0);
                st.set_prompt_ids(i0);
            }
            // 做好之後：空白可視化、時間格式「秒數」、歌詞表欄位兩欄都關，和 Qt 版
            // 同一份樣本（第 4 行是有半形空白的英文單位）並排；畫完放回原樣
            if *code == "zh" {
                let sample = concat!(
                    "[ti:藍圖樣本]\n",
                    "[00:00.50]<00:00.50>朝<00:00.80>の<00:01.00>光<00:01.40>が<00:01.60>窓<00:01.90>に<00:02.10>届<00:02.40>く<00:02.70>\n",
                    "[00:00.50]晨光照到窗邊\n",
                    "[00:03.00]<00:03.00>静<00:03.30>か<00:03.50>な<00:03.70>部屋<00:04.10>で<00:04.40>\n",
                    "[00:03.00]在安靜的房間裡\n",
                    "[00:05.00]<00:05.00>白<00:05.30>い<00:05.50>紙<00:05.80>に<00:06.00>線<00:06.30>を<00:06.50>引<00:06.80>く<00:07.10>\n",
                    "[00:05.00]在白紙上畫線\n",
                    "[00:07.50]<00:07.50>Good <00:08.00>morning, <00:08.60>blue <00:09.00>sky<00:09.50>\n",
                    "[00:07.50]早安，藍天\n",
                    "@Ruby1=朝,あさ\n@Ruby2=光,ひかり\n@Ruby3=窓,まど\n@Ruby4=届,とど\n@Ruby5=静,しず\n@Ruby6=部屋,へや\n",
                    "@Ruby7=白,しろ\n@Ruby8=紙,かみ\n@Ruby9=線,せん\n@Ruby10=引,ひ\n",
                );
                if out.write("viewopt-sample.lrc", sample.as_bytes()).is_ok()
                    && let Ok(s) =
                        crate::studio_table::open(&out.dir.join("viewopt-sample.lrc"), None, None)
                {
                    let tb = st.global::<crate::StudioTable>();
                    let before = tb.get_rows();
                    tb.set_rows(crate::studio_table::rows(&s));
                    tb.set_ws_style(1);
                    let shot = |name: &str, caption: &str, shots: &mut Vec<Shot>| {
                        let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                        save(&out, shots, name, caption.into(), w, h, &rgb);
                    };
                    shot(
                        "studio-viewopt-whitespace",
                        "Studio 主視窗（空白可視化）",
                        &mut shots,
                    );
                    tr.set_time_text("3.120 / 264.441".into());
                    shot(
                        "studio-viewopt-seconds",
                        "Studio 主視窗（時間格式：秒數）",
                        &mut shots,
                    );
                    tr.set_time_text("00:03.120 / 04:24.441".into());
                    tb.set_col_head(false);
                    tb.set_col_singer(false);
                    shot(
                        "studio-viewopt-columns",
                        "Studio 主視窗（歌詞表欄位都關）",
                        &mut shots,
                    );
                    tb.set_col_head(true);
                    tb.set_col_singer(true);
                    tb.set_rows(before);
                }
            }
            // 右鍵選單（主視窗第 6 塊）：只畫中文；所有指令當作做好了（選單照指令表的全部項目），在第 2 行的單位上打開 S2、
            // 時間軸方塊上打開 S9——和 Qt 版 context_menus_shot.py 的 S2、S9 並排
            if *code == "zh" {
                st.global::<crate::StudioContext>()
                    .on_label(|t| crate::menu_label(&t).into());
                // 右鍵的路線：在各處模擬按右鍵，記下送到哪一區（回空字串＝不開選單），和預期比對；出圖之前做，不影響畫面
                {
                    let got: Rc<std::cell::RefCell<Vec<(String, i32)>>> = Rc::default();
                    let g2 = got.clone();
                    st.global::<crate::StudioContext>()
                        .on_prepare(move |area, a, _, _| {
                            g2.borrow_mut().push((area.to_string(), a));
                            slint::SharedString::new()
                        });
                    use slint::platform::{PointerEventButton, WindowEvent};
                    let probes: [(&str, f32, f32, &str, i32); 15] = [
                        ("行號", 50.0, 178.0, "S1", 0),
                        ("單位", 330.0, 178.0, "S2", 0),
                        ("翻譯列", 50.0, 230.0, "S5", 1),
                        ("欄位標題", 600.0, 132.0, "S6", -1),
                        ("表尾空白", 600.0, 640.0, "S7", -1),
                        ("時間尺", 600.0, 715.0, "S8", -1),
                        ("方塊", 195.0, 804.0, "S9", 0),
                        ("預覽", 1250.0, 250.0, "S18", -1),
                        ("時間顯示", 295.0, 61.0, "S21", -1),
                        ("速度", 435.0, 61.0, "S21", -1),
                        ("狀態列", 300.0, 887.0, "S22", 0),
                        ("工作目錄欄", 917.0, 887.0, "S22", 1),
                        ("輸出裝置欄", 1088.0, 887.0, "S22", 2),
                        ("列名", 30.0, 804.0, "S24", 0),
                        ("屬性的時間欄", 1300.0, 433.0, "S12", 0),
                    ];
                    let mut report = String::new();
                    let mut bad = Vec::new();
                    for (name, x, y, want, wa) in probes {
                        got.borrow_mut().clear();
                        let position = slint::LogicalPosition::new(x, y);
                        let w = st.window();
                        w.dispatch_event(WindowEvent::PointerMoved { position });
                        w.dispatch_event(WindowEvent::PointerPressed {
                            position,
                            button: PointerEventButton::Right,
                        });
                        w.dispatch_event(WindowEvent::PointerReleased {
                            position,
                            button: PointerEventButton::Right,
                        });
                        let g = got.borrow().clone();
                        let ok = g.len() == 1 && g[0].0 == want && (wa < 0 || g[0].1 == wa);
                        let _ = writeln!(
                            report,
                            "{} {name}（{x}, {y}）→ {g:?}，預期 {want}",
                            if ok { "✓" } else { "✗" }
                        );
                        if !ok {
                            bad.push(name);
                        }
                    }
                    // 右欄的分隔線：從 1057 拖到 957（右欄 380 → 480）、再拖到最左（夾在視窗寬減 600＝840）、連按兩下回 380
                    let drag = |x0: f32, x1: f32| {
                        let w = st.window();
                        let y = 400.0;
                        w.dispatch_event(WindowEvent::PointerMoved {
                            position: slint::LogicalPosition::new(x0, y),
                        });
                        w.dispatch_event(WindowEvent::PointerPressed {
                            position: slint::LogicalPosition::new(x0, y),
                            button: PointerEventButton::Left,
                        });
                        for k in 1..=10 {
                            let x = x0 + (x1 - x0) * k as f32 / 10.0;
                            w.dispatch_event(WindowEvent::PointerMoved {
                                position: slint::LogicalPosition::new(x, y),
                            });
                        }
                        w.dispatch_event(WindowEvent::PointerReleased {
                            position: slint::LogicalPosition::new(x1, y),
                            button: PointerEventButton::Left,
                        });
                    };
                    drag(1057.0, 957.0);
                    let w1 = st.get_side_w();
                    drag(957.0, 100.0);
                    let w2 = st.get_side_w();
                    let _ = writeln!(
                        report,
                        "分隔線：拖 100 → 右欄 {w1}（預期 480）；拖到最左 → {w2}（預期 840）"
                    );
                    if (w1 - 480.0).abs() > 0.5 || (w2 - 840.0).abs() > 0.5 {
                        bad.push("分隔線");
                    }
                    st.set_side_w(380.0);
                    // 時間軸上方的分隔線：往下拖 100（高照內容 → 夾在最少一列）；列上滾輪往下一格＝列往上捲 30
                    let h0 = st.get_tl_height();
                    let split_y = 900.0 - 26.0 - h0 - 2.5;
                    {
                        let w = st.window();
                        let p0 = slint::LogicalPosition::new(600.0, split_y);
                        w.dispatch_event(WindowEvent::PointerMoved { position: p0 });
                        w.dispatch_event(WindowEvent::PointerPressed {
                            position: p0,
                            button: PointerEventButton::Left,
                        });
                        for k in 1..=10 {
                            let p = slint::LogicalPosition::new(600.0, split_y + 10.0 * k as f32);
                            w.dispatch_event(WindowEvent::PointerMoved { position: p });
                        }
                        let p1 = slint::LogicalPosition::new(600.0, split_y + 100.0);
                        w.dispatch_event(WindowEvent::PointerReleased {
                            position: p1,
                            button: PointerEventButton::Left,
                        });
                    }
                    let h1 = st.get_tl_height();
                    {
                        let w = st.window();
                        let p = slint::LogicalPosition::new(600.0, 900.0 - 26.0 - 10.0);
                        w.dispatch_event(WindowEvent::PointerMoved { position: p });
                        w.dispatch_event(WindowEvent::PointerScrolled {
                            position: p,
                            delta_x: 0.0,
                            delta_y: -60.0,
                        });
                    }
                    let ly = st.get_tl_lane_y();
                    let _ = writeln!(
                        report,
                        "時間軸：高 {h0} → 拖 100 後 {h1}（預期 118）；往下捲一格 → 列的捲動 {ly}（預期 -30 或捲到底 {}）",
                        118.0 - h0
                    );
                    if (h1 - 118.0_f32.min(h0)).abs() > 0.5
                        || (ly - (-30.0_f32).max(118.0 - h0)).abs() > 0.5
                    {
                        bad.push("時間軸分隔線");
                    }
                    if let Err(e) = out.write("studio-ctx-routing.txt", report.as_bytes()) {
                        println!("寫不出 studio-ctx-routing.txt：{e}");
                    }
                    assert!(bad.is_empty(), "右鍵的路線不對：{bad:?}\n{report}");
                }
                // 指令全部當作做好了；動態子選單照樣本的軌填（樣本只有一條翻譯軌），沒有內容的不出現（和程式裡一樣）
                let cmds = crate::studio_menus::Commands::attach(&st, |_| {});
                let dynamic = crate::studio_menus::dynamic_menus();
                for id in crate::studio_menus::STUDIO_IDS {
                    cmds.show(id, !dynamic.contains(id));
                }
                cmds.set_dynamic(
                    "menu.view.translation",
                    vec![crate::DynItem {
                        title: crate::tf("LyricsTable", "翻譯 {0}", &["1"]).into(),
                        enabled: true,
                        checkable: true,
                        checked: true,
                    }],
                );
                cmds.show("menu.view.translation", true);
                // 時間軸拖矮、捲過一格的樣子（看時間尺有沒有蓋好捲上去的列）
                {
                    let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                    save(
                        &out,
                        &mut shots,
                        "studio-timeline-short",
                        "Studio 時間軸拖矮並往下捲（中文）".into(),
                        w,
                        h,
                        &rgb,
                    );
                    st.set_tl_h(-1.0);
                }
                // 預覽放上方（和藍圖 bp-ergo-preview-top 並排）
                {
                    st.set_pv_pos(1);
                    // 框變了重算「符合預覽框」（主程式經 pv-resized，這裡直接叫）
                    let refit = |pv: &crate::studio_preview::Preview| {
                        // 框高是 changed 回呼算的，要先跑過一輪才是新的值
                        slint::platform::update_timers_and_animations();
                        pv.refit(
                            f64::from(st.get_pv_frame_w()),
                            f64::from(st.get_pv_frame_h()),
                            None,
                        );
                    };
                    if let Some(pv) = preview_keep.as_ref() {
                        refit(pv);
                    }
                    let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                    save(
                        &out,
                        &mut shots,
                        "studio-pvtop",
                        "Studio 預覽放上方（中文）".into(),
                        w,
                        h,
                        &rgb,
                    );
                    // 精簡條（和藍圖 bp-ergo-preview-strip 並排）：目前這一行與下一行、框高約視窗 14%
                    if let Some(pv) = preview_keep.as_ref() {
                        let o = pv.opts();
                        pv.set_opts(crate::studio_preview::Opts { look: 2, ..o }, None);
                        st.set_pv_compact(true);
                        refit(pv);
                        // 換外觀會重建歌詞；主程式每一格送位置，出圖沒有，補一次
                        pv.seek(3120.0);
                        let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                        save(
                            &out,
                            &mut shots,
                            "studio-pvstrip",
                            "Studio 預覽放上方的精簡條（中文）".into(),
                            w,
                            h,
                            &rgb,
                        );
                        pv.set_opts(o, None);
                        pv.seek(3120.0);
                        st.set_pv_compact(false);
                    }
                    st.set_pv_pos(0);
                    if let Some(pv) = preview_keep.as_ref() {
                        refit(pv);
                    }
                }
                // 右欄的讀音分頁（和藍圖 bp-studio-main-zh-tab-reading 並排）：內容是主程式的讀音模組會填的樣子
                // （第 2 行「静かな部屋で」、整行假名打好、全部對得上）；歌詞用日文字型（PV-408）
                {
                    let g = st.global::<crate::StudioReadingTab>();
                    let p = crate::plain;
                    let tp = |x: &str| crate::tc("Panels", "", x);
                    g.set_original_label(tp("原文行：").trim_end_matches(['：', ':']).into());
                    g.set_kana_label(tp("整行假名(&K)：").trim_end_matches(['：', ':']).into());
                    g.set_apply_text(p(&tp("套用(&A)")).into());
                    g.set_tool_texts(ss(crate::studio_readingpanel::TOOLS
                        .iter()
                        .map(|(id, src)| p(&crate::tc("Menu", id, src)))
                        .collect()));
                    g.set_tool_enabled(slint::ModelRc::new(slint::VecModel::from(vec![true; 3])));
                    g.set_original("静かな部屋で".into());
                    g.set_kana("しずかなへやで".into());
                    g.set_kana_enabled(true);
                    g.set_units(
                        crate::studio_readingpanel::units_text(&[
                            ("静".into(), vec!["しず".into()]),
                            ("か".into(), vec![]),
                            ("な".into(), vec![]),
                            ("部屋".into(), vec!["へや".into()]),
                            ("で".into(), vec![]),
                        ])
                        .into(),
                    );
                    g.set_can_apply(true);
                    g.set_font(
                        crate::studio_table::edit_family(Some(karastella_core::fontrun::Cjk::Ja))
                            .into(),
                    );
                    st.set_side_tab(crate::studio_readingpanel::TAB);
                    let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                    save(
                        &out,
                        &mut shots,
                        "studio-tab-reading",
                        "Studio 右欄的讀音分頁（中文）".into(),
                        w,
                        h,
                        &rgb,
                    );
                    st.set_side_tab(0);
                }
                // 右欄的翻譯分頁（和藍圖 bp-studio-main-zh-tab-translation 並排）：翻譯模組照出圖的這份文件填（第 2 行選著）
                if let Ok(mut s) =
                    crate::studio_table::open(&out.dir.join("blueprint-sample.lrc"), None, None)
                {
                    // 選第 2 行（歌詞表第 3 列＝主歌詞第 2 行的行頭；同主視窗出圖）
                    if let Some(v) = s.row_view(2) {
                        s.select(karastella_core::edit::selection::Selection::at(
                            v.track,
                            v.line,
                            karastella_core::edit::selection::Station::Head,
                        ));
                    }
                    let host = crate::studio_translation::Host {
                        with_session: {
                            let ss = std::rc::Rc::new(std::cell::RefCell::new(s));
                            std::rc::Rc::new(
                                move |f: &mut dyn FnMut(
                                    &mut karastella_core::edit::session::Session,
                                )| {
                                    f(&mut ss.borrow_mut());
                                    true
                                },
                            )
                        },
                        tapping: std::rc::Rc::new(|| false),
                        jump: std::rc::Rc::new(|_, _| {}),
                        changed: std::rc::Rc::new(|| {}),
                        status: std::rc::Rc::new(|_: &str| {}),
                    };
                    let pp = crate::studio_translation::Panel::new(host);
                    pp.attach(&st);
                    st.set_side_tab(crate::studio_translation::TAB);
                    pp.set_open(true);
                    let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                    save(
                        &out,
                        &mut shots,
                        "studio-tab-translation",
                        "Studio 右欄的翻譯分頁（中文）".into(),
                        w,
                        h,
                        &rgb,
                    );
                    st.set_side_tab(0);
                    pp.set_open(false);
                }
                // 右欄的驗證分頁（和藍圖 bp-studio-main-zh-tab-validation 並排）：樣本列同驗證面板的出圖（選第 1 項）
                {
                    let g = st.global::<crate::StudioValidationTab>();
                    crate::studio_validation::shot_tab(&g);
                    st.set_side_tab(crate::studio_validation::TAB);
                    let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                    save(
                        &out,
                        &mut shots,
                        "studio-tab-validation",
                        "Studio 右欄的驗證分頁（中文）".into(),
                        w,
                        h,
                        &rgb,
                    );
                    st.set_side_tab(0);
                }
                // 文字整備工作區（和藍圖 bp-studio-main-zh-textprep 並排）：右欄 520、上半部文字面板、下面停在讀音分頁、預覽收起
                // （主程式切到「文字整備」時 workspace 照 builtin_panels＋builtin_splits 擺成這樣；讀音分頁沿用上面填的樣子）
                if let Ok(s) =
                    crate::studio_table::open(&out.dir.join("blueprint-sample.lrc"), None, None)
                {
                    use crate::studio_textpanel as stp;
                    let g = st.global::<crate::StudioTextTab>();
                    stp::texts(&g);
                    g.set_close_text(crate::tc("Document", "", "關閉").into());
                    g.set_text(s.panel_text().into());
                    g.set_font(stp::main_font(s.document()).into());
                    let (note, warn) = stp::note(false, false);
                    g.set_note(note.into());
                    g.set_warn(warn);
                    g.set_dirty(false);
                    st.set_pv_shown(false);
                    st.invoke_fit_side(
                        crate::studio_workspace::builtin_splits("text")
                            .geom
                            .map_or(380, |g| g[0]) as f32,
                    );
                    st.set_tp_shown(true);
                    st.set_side_tab(crate::studio_readingpanel::TAB);
                    let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                    save(
                        &out,
                        &mut shots,
                        "studio-ws-textprep",
                        "Studio 文字整備工作區：右欄的文字面板＋讀音分頁（中文）".into(),
                        w,
                        h,
                        &rgb,
                    );
                    // 空白可視化與右鍵選單（S15：復原、剪下…＋套用、捨棄＋空白可視化）
                    {
                        use slint::platform::{PointerEventButton, WindowEvent};
                        g.set_text(
                            "朝の光が 窓に届く\n静かな　部屋で \nGood morning, blue sky\n".into(),
                        );
                        g.set_dirty(true);
                        st.global::<crate::StudioContext>()
                            .on_prepare(|area, _, _, _| area);
                        let _ = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                        let spaces = crate::studio_spaces::Spaces::new(&st);
                        spaces.tick(1);
                        // 半形、全形、行尾各一個，加上英文那一行三個
                        assert_eq!(spaces.count(), 6, "文字面板的空白記號數目不對");
                        let position = slint::LogicalPosition::new(
                            g.get_edit_x() + 60.0,
                            g.get_edit_y() + 40.0,
                        );
                        let button = PointerEventButton::Right;
                        let win = st.window();
                        win.dispatch_event(WindowEvent::PointerMoved { position });
                        win.dispatch_event(WindowEvent::PointerPressed { position, button });
                        win.dispatch_event(WindowEvent::PointerReleased { position, button });
                        let ops = st.global::<crate::TextOps>();
                        assert_eq!(
                            ops.get_target(),
                            "S15",
                            "文字框裡按右鍵沒有送到文字面板的選單"
                        );
                        let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                        save(
                            &out,
                            &mut shots,
                            "studio-ctx-textpanel",
                            "Studio 文字面板：空白記號與右鍵選單（中文）".into(),
                            w,
                            h,
                            &rgb,
                        );
                        // 點別的地方關掉選單
                        for ev in [
                            WindowEvent::PointerPressed {
                                position: slint::LogicalPosition::new(300.0, 640.0),
                                button: PointerEventButton::Left,
                            },
                            WindowEvent::PointerReleased {
                                position: slint::LogicalPosition::new(300.0, 640.0),
                                button: PointerEventButton::Left,
                            },
                        ] {
                            win.dispatch_event(ev);
                        }
                        g.set_dirty(false);
                        spaces.tick(0);
                    }
                    st.set_tp_shown(false);
                    st.set_pv_shown(true);
                    st.set_side_w(380.0);
                    st.set_side_tab(0);
                }
                // 校對工作區（和藍圖 bp-studio-main-zh-proof 並排）：右欄 560、預覽 300、分頁不放驗證、
                // 時間軸下面接驗證清單（三欄；樣本列同驗證分頁的出圖）
                {
                    let g = st.global::<crate::StudioValidationTab>();
                    crate::studio_validation::shot_tab(&g);
                    st.invoke_fit_side(
                        crate::studio_workspace::builtin_splits("proof")
                            .geom
                            .map_or(380, |g| g[0]) as f32,
                    );
                    st.set_va_bottom(true);
                    st.set_va_shown(true);
                    let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                    save(
                        &out,
                        &mut shots,
                        "studio-ws-proof",
                        "Studio 校對工作區：大預覽＋時間軸下面的驗證清單（中文）".into(),
                        w,
                        h,
                        &rgb,
                    );
                    st.set_va_shown(false);
                    st.set_va_bottom(false);
                    st.set_side_w(380.0);
                }
                for (area, x, y) in [
                    ("S2", 420.0f32, 300.0f32),
                    ("S9", 700.0, 800.0),
                    ("S6", 600.0, 132.0),
                    ("S21", 435.0, 61.0),
                ] {
                    st.invoke_show_ctx(area.into(), slint::LogicalPosition::new(x, y));
                    let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                    // 關掉這個選單再畫下一張（Esc）
                    for ev in [
                        slint::platform::WindowEvent::KeyPressed {
                            text: slint::platform::Key::Escape.into(),
                        },
                        slint::platform::WindowEvent::KeyReleased {
                            text: slint::platform::Key::Escape.into(),
                        },
                    ] {
                        st.window().dispatch_event(ev);
                    }
                    save(
                        &out,
                        &mut shots,
                        &format!("studio-ctx-{area}"),
                        format!("Studio 右鍵選單 {area}（中文）"),
                        w,
                        h,
                        &rgb,
                    );
                }
            }
            let _ = st.hide();
        }
        drop(preview_keep);
        // 藍圖樣稿：Studio 主視窗：每種語言一般、空狀態；中文另有深色與最小視窗
        let mut variants: Vec<(&str, bool, bool, (u32, u32))> = vec![
            ("", false, false, (1440, 900)),
            ("-empty", true, false, (1440, 900)),
        ];
        if *code == "zh" {
            variants.push(("-dark", false, true, (1440, 900)));
            variants.push(("-min", false, false, (1024, 640)));
        }
        if *code == "zh" {
            // 平板的藍圖樣稿（docs/design/tablet-adaptation.md、player.md、quick-tap.md）
            for s in crate::blueprint_android::shots() {
                // 電視的樣稿：畫面畫成留邊之後的大小，放進整個電視畫面的中間（design/player §6.4）
                let (rw, rh) = s.inner.unwrap_or((s.w, s.h));
                window.set_size(slint::PhysicalSize::new(rw, rh));
                (s.show)();
                use slint::language::ColorScheme;
                use slint::private_unstable_api::re_exports::WindowInner;
                let ctx = WindowInner::from_pub(&window).context();
                let dark = s.name.ends_with("-dark");
                if dark {
                    ctx.set_color_scheme(ColorScheme::Dark);
                }
                let mut rgb = if dark {
                    grab_settled(&window, rw, rh, s.bg)
                } else {
                    grab(&window, rw, rh, s.bg)
                };
                if dark {
                    ctx.set_color_scheme(ColorScheme::Unknown);
                }
                if s.inner.is_some() {
                    rgb = framed(&rgb, (rw, rh), (s.w, s.h), s.bg);
                }
                save(&out, &mut shots, s.name, s.caption.clone(), s.w, s.h, &rgb);
                (s.hide)();
            }
            if let Some(bp) = crate::blueprint::reading_table() {
                window.set_size(slint::PhysicalSize::new(860, 560));
                let _ = bp.show();
                let rgb = grab(&window, 860, 560, [0xf3, 0xf3, 0xf3]);
                save(
                    &out,
                    &mut shots,
                    "bp-reading-table",
                    "我的讀音表（藍圖樣稿）".to_string(),
                    860,
                    560,
                    &rgb,
                );
                let _ = bp.hide();
            }
            // 做好之後：正式的我的讀音表，藍圖同一份樣本寫進輸出資料夾裡的設定資料夾
            if let Ok(cd) =
                karastella_core::sandbox::ConfigDir::open(&out.dir.join("config-readings"), true)
            {
                let cd = Rc::new(cd);
                match crate::studio_readingtable::write_sample(&cd)
                    .map_err(|e| e.diagnostic().code)
                    .and_then(|()| {
                        crate::studio_readingtable::shot_dialog(cd.clone())
                            .map_err(|e| e.to_string())
                    }) {
                    Ok(d) => {
                        window.set_size(slint::PhysicalSize::new(860, 560));
                        let _ = d.show();
                        let rgb = grab(&window, 860, 560, [0xf3, 0xf3, 0xf3]);
                        save(
                            &out,
                            &mut shots,
                            "studio-reading-table",
                            "我的讀音表（做好之後）".to_string(),
                            860,
                            560,
                            &rgb,
                        );
                        let _ = d.hide();
                    }
                    Err(e) => println!("我的讀音表的樣本寫不出來：{e}"),
                }
            }
            // 新增讀音的小對話框（Qt 版 PairDialog 同一個版面；讀音不是假名時的說明）
            if let Ok(d) = crate::studio_readingtable::shot_pair("運命", "fate") {
                window.set_size(slint::PhysicalSize::new(380, 170));
                let _ = d.show();
                let rgb = grab(&window, 380, 170, [0xf3, 0xf3, 0xf3]);
                save(
                    &out,
                    &mut shots,
                    "studio-reading-pair",
                    "新增讀音（做好之後）".to_string(),
                    380,
                    170,
                    &rgb,
                );
                let _ = d.hide();
            }
            // 藍圖：歌詞內製作資訊的專屬名牌（名字為合成資料）
            if let Ok(bp) = crate::BpCreditPlates::new() {
                let c = |icon: &str, label: &str, name: &str, sub: &str| crate::BpCredit {
                    icon: icon.into(),
                    label: label.into(),
                    name: name.into(),
                    sub: sub.into(),
                };
                bp.set_items(slint::ModelRc::new(slint::VecModel::from(vec![
                    c("mic", "唄", "星野ミライ", ""),
                    c("mic", "歌手", "青空バンド", ""),
                    c("people", "feat.", "灯ルカ", ""),
                    c("mask", "CV", "ユイ", "CV：春野サキ"),
                    c("mic", "Vocal", "DJ-NOVA", "(RAP)"),
                    c("pen", "作詞", "鈴木文", ""),
                    c("note", "作曲", "森ハルト", ""),
                    c("sliders", "編曲", "高橋レン", ""),
                    c("star", "監製", "陳大文", ""),
                    c("phones", "Mixed by", "Lee Min", ""),
                    c("globe", "翻譯", "王小明", ""),
                    c("disc", "專輯", "夏の終わりに - Single", ""),
                    c("tv", "主題曲", "アニメ「架空の街」エンディングテーマ", ""),
                ])));
                let (w, h) = (1500, 980);
                window.set_size(slint::PhysicalSize::new(w, h));
                let _ = bp.show();
                let rgb = grab(&window, w, h, [0x2a, 0x2d, 0x33]);
                save(
                    &out,
                    &mut shots,
                    "bp-credit-plates",
                    "藍圖：歌詞內製作資訊的專屬名牌（兩種樣式＋圖示）".to_string(),
                    w,
                    h,
                    &rgb,
                );
                let _ = bp.hide();
            }
            if let Some(bp) = crate::blueprint::font_library() {
                window.set_size(slint::PhysicalSize::new(1000, 640));
                let _ = bp.show();
                let rgb = grab(&window, 1000, 640, [0xf3, 0xf3, 0xf3]);
                save(
                    &out,
                    &mut shots,
                    "bp-font-library",
                    "字型管理庫（藍圖樣稿）".to_string(),
                    1000,
                    640,
                    &rgb,
                );
                let _ = bp.hide();
            }
            if let Some(bp) = crate::blueprint::ergo_settings() {
                window.set_size(slint::PhysicalSize::new(860, 720));
                let _ = bp.show();
                let rgb = grab(&window, 860, 720, [0xf3, 0xf3, 0xf3]);
                save(
                    &out,
                    &mut shots,
                    "bp-ergo-settings",
                    "人體工學草稿（選項「檢視」頁）".to_string(),
                    860,
                    720,
                    &rgb,
                );
                let _ = bp.hide();
            }
            for which in [
                "preview-top",
                "preview-strip",
                "preview-hidden",
                "table-zoom",
                "timeline-zoom",
            ] {
                if let Some(bp) = crate::blueprint::studio_main_ergo(which) {
                    window.set_size(slint::PhysicalSize::new(1440, 900));
                    let _ = bp.show();
                    let rgb = grab(&window, 1440, 900, [0xf3, 0xf3, 0xf3]);
                    save(
                        &out,
                        &mut shots,
                        &format!("bp-ergo-{which}"),
                        format!("人體工學草稿（{which}）"),
                        1440,
                        900,
                        &rgb,
                    );
                    let _ = bp.hide();
                }
            }
            for (ws, tag) in [(1, "textprep"), (2, "proof")] {
                if let Some(bp) = crate::blueprint::studio_main_ws(ws) {
                    window.set_size(slint::PhysicalSize::new(1440, 900));
                    let _ = bp.show();
                    let rgb = grab(&window, 1440, 900, [0xf3, 0xf3, 0xf3]);
                    save(
                        &out,
                        &mut shots,
                        &format!("bp-studio-main-zh-{tag}"),
                        format!("藍圖樣稿：Studio 主視窗工作區（{tag}）"),
                        1440,
                        900,
                        &rgb,
                    );
                    let _ = bp.hide();
                }
            }
            for (tab, tag) in [
                (1, "tab-reading"),
                (2, "tab-translation"),
                (3, "tab-validation"),
            ] {
                if let Some(bp) = crate::blueprint::studio_main_tab(tab) {
                    window.set_size(slint::PhysicalSize::new(1440, 900));
                    let _ = bp.show();
                    let rgb = grab(&window, 1440, 900, [0xf3, 0xf3, 0xf3]);
                    save(
                        &out,
                        &mut shots,
                        &format!("bp-studio-main-zh-{tag}"),
                        format!("藍圖樣稿：Studio 主視窗右欄分頁（{tag}）"),
                        1440,
                        900,
                        &rgb,
                    );
                    let _ = bp.hide();
                }
            }
            // 藍圖試玩版（blueprint_play）：分頁可以點、右下角的試玩列；模擬點「讀音」分頁與試玩列的「上方（完整）」，看有沒有跟著換
            if let Some(bp) = crate::blueprint::studio_main_play("右欄分頁") {
                window.set_size(slint::PhysicalSize::new(1440, 900));
                let _ = bp.show();
                let click = |x: f32, y: f32| {
                    let p = slint::LogicalPosition::new(x, y);
                    for ev in [
                        slint::platform::WindowEvent::PointerMoved { position: p },
                        slint::platform::WindowEvent::PointerPressed {
                            position: p,
                            button: slint::platform::PointerEventButton::Left,
                        },
                        slint::platform::WindowEvent::PointerReleased {
                            position: p,
                            button: slint::platform::PointerEventButton::Left,
                        },
                    ] {
                        bp.window().dispatch_event(ev);
                    }
                };
                let rgb = grab(&window, 1440, 900, [0xf3, 0xf3, 0xf3]);
                save(
                    &out,
                    &mut shots,
                    "bp-play-studio-main",
                    "藍圖試玩版：Studio 主視窗（右下角試玩列）".into(),
                    1440,
                    900,
                    &rgb,
                );
                // 試玩列在右下角：左上 (1440-16-560, 900-40-252)；「右欄分頁 ▸ 讀音」與「預覽 ▸ 上方（完整）」照畫面量的位置
                let before = (bp.get_side_tab(), bp.get_pv_mode());
                let (bx, by) = (1440.0 - 16.0 - 560.0, 900.0 - 40.0 - 252.0);
                click(bx + 153.0, by + 75.0);
                click(bx + 179.0, by + 109.0);
                let rgb = grab(&window, 1440, 900, [0xf3, 0xf3, 0xf3]);
                save(
                    &out,
                    &mut shots,
                    "bp-play-studio-main-clicked",
                    "藍圖試玩版：點了讀音分頁與預覽放上方".into(),
                    1440,
                    900,
                    &rgb,
                );
                println!(
                    "藍圖試玩：點試玩列前 分頁 {}、預覽 {}；點了之後 分頁 {}、預覽 {}",
                    before.0,
                    before.1,
                    bp.get_side_tab(),
                    bp.get_pv_mode()
                );
                assert_eq!(
                    (bp.get_side_tab(), bp.get_pv_mode()),
                    (1, 1),
                    "藍圖試玩：點試玩列沒有換到讀音分頁與上方預覽"
                );
                // 「對話框」那一列：點第 2 顆（辨識結果）＝要程式開第 1 張（試玩版另開視窗；這裡只記下送出的號碼）
                let asked = std::rc::Rc::new(std::cell::Cell::new(-1));
                let a2 = asked.clone();
                bp.on_play_dialog(move |i| a2.set(i));
                click(bx + 235.0, by + 211.0);
                assert_eq!(
                    asked.get(),
                    1,
                    "藍圖試玩：點「辨識結果 B-7」沒有送出開對話框"
                );
                let _ = bp.hide();
            }
            for (kind, tag) in [(1, "missing"), (2, "loadfail"), (3, "openfail")] {
                if let Some(bp) = crate::blueprint::studio_main_fail(kind) {
                    window.set_size(slint::PhysicalSize::new(1440, 900));
                    let _ = bp.show();
                    let rgb = grab(&window, 1440, 900, [0xf3, 0xf3, 0xf3]);
                    save(
                        &out,
                        &mut shots,
                        &format!("bp-studio-main-zh-{tag}"),
                        format!("藍圖樣稿：Studio 主視窗失敗的顯示（{tag}）"),
                        1440,
                        900,
                        &rgb,
                    );
                    let _ = bp.hide();
                }
            }
        }
        if let Some(bp) = crate::blueprint::studio_main_tap(code) {
            window.set_size(slint::PhysicalSize::new(1440, 900));
            let _ = bp.show();
            let rgb = grab(&window, 1440, 900, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                &format!("bp-studio-main-{code}-tap"),
                format!("藍圖樣稿：Studio 主視窗打點中（{lang}）"),
                1440,
                900,
                &rgb,
            );
            let _ = bp.hide();
        }
        for (tag, empty, dark, (w, h)) in variants {
            if let Some(bp) = crate::blueprint::studio_main(code, empty, dark, (w, h)) {
                window.set_size(slint::PhysicalSize::new(w, h));
                let _ = bp.show();
                let bg = if dark {
                    [0x20, 0x20, 0x20]
                } else {
                    [0xf3, 0xf3, 0xf3]
                };
                let rgb = grab(&window, w, h, bg);
                save(
                    &out,
                    &mut shots,
                    &format!("bp-studio-main-{code}{tag}"),
                    format!("藍圖樣稿：Studio 主視窗（{lang}{tag}）"),
                    w,
                    h,
                    &rgb,
                );
                let _ = bp.hide();
            }
        }
        // 檢視設定變化的主視窗樣稿（空白可視化、秒數、歌詞表欄位；只畫中文）
        if *code == "zh" {
            for which in ["whitespace", "seconds", "columns"] {
                if let Some(bp) = crate::blueprint::studio_main_view_options(which) {
                    window.set_size(slint::PhysicalSize::new(1440, 900));
                    let _ = bp.show();
                    let rgb = grab(&window, 1440, 900, [0xf3, 0xf3, 0xf3]);
                    save(
                        &out,
                        &mut shots,
                        &format!("bp-viewopt-{which}"),
                        format!("藍圖樣稿：Studio 主視窗（{which}）"),
                        1440,
                        900,
                        &rgb,
                    );
                    let _ = bp.hide();
                }
            }
        }
        // 平板的打點畫面（按鈕的向量圖示、行尾的站；樣本一行）
        if let Ok(lv) = crate::LyricsView::new() {
            use slint::{ModelRc, VecModel};
            let unit = |t: &str, timed: bool, cursor: bool| crate::TUnit {
                text: t.into(),
                timed,
                cursor,
                ..Default::default()
            };
            let line = crate::TLine {
                line: 0,
                first: 0,
                no: 1,
                first_row: true,
                last_row: true,
                units: ModelRc::new(VecModel::from(vec![
                    unit("漢", true, false),
                    unit("字", false, true),
                ])),
                head_cursor: false,
                end_cursor: true,
                end_timed: false,
                current: true,
                ..Default::default()
            };
            lv.set_tap_lines(ModelRc::new(VecModel::from(vec![line])));
            lv.set_tap_title("01 Song".into());
            lv.set_tap_clock("01:01".into());
            lv.set_tap_mode(true);
            let (w, h) = (1200, 400);
            window.set_size(slint::PhysicalSize::new(w, h));
            let _ = lv.show();
            let rgb = grab(&window, w, h, [0x10, 0x14, 0x18]);
            save(
                &out,
                &mut shots,
                &format!("tap-{code}"),
                format!("平板的打點畫面（{lang}）"),
                w,
                h,
                &rgb,
            );
            let _ = lv.hide();
        }
        // Studio 的影響預覽（樣本：分割一行、會丟一個時間）
        {
            use crate::studio_impact::{Outcome, Row};
            let rows = vec![
                Row {
                    line: "3".into(),
                    place: crate::tc("LineOps", "", "分割"),
                    before: "あいうえお".into(),
                    after: "あいう".into(),
                    result: Outcome::Loses,
                    lost: crate::tc("Segmenting", "", "時間 {0}").replace("{0}", "00:03.000"),
                    choice: "—".into(),
                    pick: crate::studio_impact::Pick::None,
                    jump: None,
                    readings: 0,
                },
                Row {
                    line: "—".into(),
                    place: crate::tc("LineOps", "", "新增"),
                    before: "—".into(),
                    after: "えお".into(),
                    result: Outcome::Modified,
                    lost: "—".into(),
                    choice: "—".into(),
                    pick: crate::studio_impact::Pick::None,
                    jump: None,
                    readings: 0,
                },
            ];
            if let Ok(d) = crate::studio_impact::open(
                &crate::tc("LineOps", "", "分割行"),
                &rows,
                &[
                    crate::tf("LineOps", "影響 {0} 行", &["2"]),
                    crate::tf("Segmenting", "將捨棄 {0} 個時間", &["1"]),
                ]
                .join(&crate::tc("Segmenting", "", "；")),
                1,
                None,
                || {},
                |_| {},
            ) {
                let (w, h) = (860, 440);
                window.set_size(slint::PhysicalSize::new(w, h));
                let _ = d.show();
                let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                save(
                    &out,
                    &mut shots,
                    &format!("impact-{code}"),
                    format!("影響預覽（{lang}）"),
                    w,
                    h,
                    &rgb,
                );
                let _ = d.hide();
            }
        }
        // Studio 的分割單位（樣本：「ありがとう」選了第 2 個分割點）
        if let Ok(d) = crate::StudioSplitDialog::new() {
            crate::studio_split::texts(&d, false);
            d.set_info(
                crate::tc("Segmenting", "", "單位：「{0}」（{1}，已有時間 {2}）")
                    .replace("{0}", "ありがとう")
                    .replace("{1}", "第 3 行第 2 個")
                    .replace("{2}", "00:12.800")
                    .into(),
            );
            let v = crate::studio_split::View {
                pieces: ["あ", "り", "が", "と", "う"]
                    .iter()
                    .map(|s| (*s).to_string())
                    .collect(),
                gaps: vec![(false, false), (true, true), (false, false), (false, false)],
                result: crate::tc("Segmenting", "", "結果：{0}")
                    .replace("{0}", "［あり 00:12.800］［がとう —］"),
                can_apply: true,
                ..Default::default()
            };
            crate::studio_split::fill(&d, &v);
            let (w, h) = (560, 300);
            window.set_size(slint::PhysicalSize::new(w, h));
            let _ = d.show();
            d.invoke_focus_strip();
            let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                &format!("split-{code}"),
                format!("分割單位（{lang}）"),
                w,
                h,
                &rgb,
            );
            let _ = d.hide();
        }
        // Studio 的整段平移、比例縮放（樣本的試算結果）
        for scale in [false, true] {
            if let Ok(d) = crate::StudioTransformDialog::new() {
                let t = crate::studio_transform::Transform::new(scale, true, None);
                crate::studio_transform::texts(&d, &t);
                let v = crate::studio_transform::View {
                    summary: crate::tc(
                        "Transform",
                        "",
                        "動到 {0} 行、{1} 個時間；最早 {2} → {3}，最晚 {4} → {5}",
                    )
                    .replace("{0}", "3")
                    .replace("{1}", "12")
                    .replace("{2}", "00:12.800")
                    .replace("{3}", "00:12.920")
                    .replace("{4}", "00:31.000")
                    .replace("{5}", "00:31.120"),
                    issues: String::new(),
                    others_off: false,
                    can_apply: true,
                    ..sample_transform()
                };
                crate::studio_transform::fill(&d, &t, &v);
                d.set_delta(120);
                let (w, h) = (600, 560);
                window.set_size(slint::PhysicalSize::new(w, h));
                let _ = d.show();
                let (w, h) = grown(&window, (w, h));
                let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                let tag = if scale { "scale" } else { "shift" };
                save(
                    &out,
                    &mut shots,
                    &format!("transform-{tag}-{code}"),
                    format!("{tag}（{lang}）"),
                    w,
                    h,
                    &rgb,
                );
                let _ = d.hide();
            }
        }
        // Studio 的鍵盤快捷鍵
        if let Some(d) = crate::studio_shortcuts::sample() {
            let (w, h) = (760, 560);
            window.set_size(slint::PhysicalSize::new(w, h));
            let _ = d.dlg.show();
            let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                &format!("shortcuts-{code}"),
                format!("鍵盤快捷鍵（{lang}）"),
                w,
                h,
                &rgb,
            );
            let _ = d.dlg.hide();
        }
        // Studio 的全曲偏移：樣本回來時對話框已經開著
        if let Some(d) = crate::studio_tidy::offset_sample() {
            let (w, h) = (520, 340);
            window.set_size(slint::PhysicalSize::new(w, h));
            let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                &format!("offset-{code}"),
                format!("全曲偏移（{lang}）"),
                w,
                h,
                &rgb,
            );
            let _ = d.hide();
        }
        // Studio 的驗證面板：字、欄名、按鈕、樣本列都由 shot_panel 填好
        if let Ok(p) = crate::studio_validation::shot_panel() {
            let (w, h) = (640, 360);
            window.set_size(slint::PhysicalSize::new(w, h));
            let _ = p.show();
            let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                &format!("validation-{code}"),
                format!("驗證面板（{lang}）"),
                w,
                h,
                &rgb,
            );
            let _ = p.hide();
        }
        // Studio 的自訂速度
        if let Ok(d) = crate::studio_speed::shot_dialog() {
            let (w, h) = (300, 140);
            window.set_size(slint::PhysicalSize::new(w, h));
            let _ = d.show();
            let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                &format!("speed-{code}"),
                format!("自訂速度（{lang}）"),
                w,
                h,
                &rgb,
            );
            let _ = d.hide();
        }
        // 貼上時間的對話框（只畫中文）
        if *code == "zh" {
            // 做好之後：正式的特殊貼上對話框（studio_app 的 paste_times 同一組字，
            // 樣本和藍圖 bp-timeclip-paste 同一組數字，用來和確認過的樣稿對照）
            if let Ok(d) = crate::StudioPasteTimesDialog::new() {
                let tt = |x: &str| crate::tc("TimeClip", "", x);
                let p = crate::plain;
                let sv = |v: Vec<String>| {
                    slint::ModelRc::new(slint::VecModel::from(
                        v.into_iter()
                            .map(slint::SharedString::from)
                            .collect::<Vec<_>>(),
                    ))
                };
                let hows = [
                    crate::studio_timeclip::split_label(&tt(
                        "依相同的字(&W)：僅貼上相同的字，不同的字不變更",
                    )),
                    crate::studio_timeclip::split_label(&tt(
                        "依順序(&Q)：不比對文字，逐站對應（行頭、每個字的開始、行尾）",
                    )),
                ];
                d.set_window_title(tt("特殊貼上（只貼時間）").into());
                d.set_note(
                    tt("已複製 {0} 行、{1} 個單位的時間。")
                        .replace("{0}", "3")
                        .replace("{1}", "21")
                        .into(),
                );
                d.set_how_title(tt("貼法").into());
                d.set_hows(sv(hows.iter().map(|x| x.0.clone()).collect()));
                d.set_how_details(sv(hows.iter().map(|x| x.1.clone()).collect()));
                d.set_mode_title(tt("平移").into());
                d.set_modes(sv([
                    "對齊選取的字原本的時間(&T)",
                    "每一行對齊目標行原本的行頭(&L)",
                    "平移到播放頭(&P)",
                    "依原本的時間(&O)",
                ]
                .iter()
                .map(|x| p(&tt(x)))
                .collect()));
                d.set_mode_details(sv(crate::studio_timeclip::mode_details(
                    &(Some(tt("行頭")), Some(12_000)),
                    None,
                )));
                d.set_playhead_ok(false);
                d.set_ok_text(p(&tt("試算…")).into());
                d.set_cancel_text(p(&crate::tc("Options", "", "取消")).into());
                let (w, h) = (520, 360);
                window.set_size(slint::PhysicalSize::new(w, h));
                let _ = d.show();
                let (w, h) = grown(&window, (w, h));
                let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                save(
                    &out,
                    &mut shots,
                    "pastetimes-zh",
                    "特殊貼上（只貼時間）：做好的".into(),
                    w,
                    h,
                    &rgb,
                );
                let _ = d.hide();
            }
            // 做好之後：一個都沒對上（真的 StudioPasteNoMatch；樣本同藍圖 bp-timeclip-nomatch）
            if let Ok(d) = crate::StudioPasteNoMatch::new() {
                let tt = |x: &str| crate::tc("TimeClip", "", x);
                d.set_window_title(tt("特殊貼上（只貼時間）").into());
                d.set_body(
                    format!(
                        "{}\n\n{}",
                        crate::studio_timeclip::refusal_text(
                            karastella_core::edit::session::TimeClipRefusal::NoMatch
                        ),
                        tt("複製的內容為「{0}…」（{1} 行、{2} 個單位），\n目標自{3}起沒有相同的文字。\n\n要改為依順序貼上（不比對文字，逐站對應）嗎？")
                            .replace("{0}", "朝の光が窓に届く")
                            .replace("{1}", "1")
                            .replace("{2}", "8")
                            .replace("{3}", "第 4 行「Good mor…」")
                    )
                    .into(),
                );
                d.set_ok_text(crate::plain(&tt("依順序貼上(&Q)")).into());
                d.set_cancel_text(crate::plain(&crate::tc("Options", "", "取消")).into());
                let (w, h) = (400, 210);
                window.set_size(slint::PhysicalSize::new(w, h));
                let _ = d.show();
                let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                save(
                    &out,
                    &mut shots,
                    "pastenomatch-zh",
                    "特殊貼上：一個都沒對上（做好的）".into(),
                    w,
                    h,
                    &rgb,
                );
                let _ = d.hide();
            }
            if let Some(d) = crate::blueprint::set_time_sample() {
                let (w, h) = (320, 130);
                window.set_size(slint::PhysicalSize::new(w, h));
                let _ = d.show();
                let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                save(
                    &out,
                    &mut shots,
                    "bp-settime",
                    "藍圖樣稿：設定時間".into(),
                    w,
                    h,
                    &rgb,
                );
                let _ = d.hide();
            }
            if let Some(d) = crate::blueprint::paste_times_sample() {
                let (w, h) = (380, 190);
                window.set_size(slint::PhysicalSize::new(w, h));
                let _ = d.show();
                let (w, h) = grown(&window, (w, h));
                let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                save(
                    &out,
                    &mut shots,
                    "bp-pastetimes",
                    "藍圖樣稿：特殊貼上（只貼時間）".into(),
                    w,
                    h,
                    &rgb,
                );
                let _ = d.hide();
            }
            // （time-clipboard §5）：Rust 版的藍圖樣稿，和 Qt 版做好的並排
            timeclip_shots(&window, &out, &mut shots);
            // 藍圖樣稿：工具 ▸ 修復捷徑…
            if let Some(d) = crate::blueprint::links_sample() {
                let (w, h) = (560, 330);
                window.set_size(slint::PhysicalSize::new(w, h));
                let _ = d.show();
                let (w, h) = grown(&window, (w, h));
                let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                save(
                    &out,
                    &mut shots,
                    "bp-repair-shortcuts",
                    "藍圖樣稿：修復捷徑".into(),
                    w,
                    h,
                    &rgb,
                );
                let _ = d.hide();
            }
            // 做好之後：正式的修復捷徑對話框，同一組五列
            if let Ok(d) = crate::studio_links::shot_dialog() {
                let (w, h) = (560, 330);
                window.set_size(slint::PhysicalSize::new(w, h));
                let _ = d.show();
                let (w, h) = grown(&window, (w, h));
                let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                save(
                    &out,
                    &mut shots,
                    "studio-repair-shortcuts",
                    "修復捷徑（做好之後）".into(),
                    w,
                    h,
                    &rgb,
                );
                let _ = d.hide();
            }
        }
        // 開一個視窗、抓圖、收起來
        macro_rules! shot {
            ($d:expr, $w:expr, $h:expr, $name:expr, $what:expr) => {{
                window.set_size(slint::PhysicalSize::new($w, $h));
                let _ = $d.show();
                let (w, h) = grown(&window, ($w, $h));
                let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                save(
                    &out,
                    &mut shots,
                    &$name,
                    format!("{}（{lang}）", $what),
                    w,
                    h,
                    &rgb,
                );
                let _ = $d.hide();
            }};
        }
        // Studio 的說明選單：快捷鍵一覽、關於——一次只建一個視窗（截圖平台抓最後建的那一個）
        if let Ok(list) = crate::studio_help::shot_shortcuts() {
            let (w, h) = (720, 540);
            window.set_size(slint::PhysicalSize::new(w, h));
            let _ = list.show();
            let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                &format!("help-shortcuts-{code}"),
                format!("鍵盤快捷鍵一覽（{lang}）"),
                w,
                h,
                &rgb,
            );
            let _ = list.hide();
        }
        // 說明的其他頁、授權、管理工作區、套用原始碼的修改（和 Qt 版的同名圖並排）
        for (id, tag) in [
            ("help.contents", "contents"),
            ("help.platforms", "platforms"),
            ("help.privacy", "privacy"),
        ] {
            if let Ok(d) = crate::studio_help::shot_page(id, lang) {
                shot!(d, 720, 540, format!("help-{tag}-{code}"), "說明的其他頁");
            }
        }
        for (empty, tag) in [(false, ""), (true, "-empty")] {
            if let Ok(d) = crate::studio_help::shot_licenses(empty) {
                shot!(
                    d,
                    900,
                    600,
                    format!("licenses-{code}{tag}"),
                    "授權與第三方聲明"
                );
            }
        }
        if let Ok(d) = crate::studio_workspace::shot_manage_only() {
            shot!(d, 460, 340, format!("workspaces-{code}"), "管理工作區");
        }
        for (ok, tag) in [(true, ""), (false, "-refused")] {
            if let Ok(d) = crate::studio_source::shot_ask(ok) {
                shot!(
                    d,
                    480,
                    170,
                    format!("source-ask-{code}{tag}"),
                    "套用原始碼的修改"
                );
            }
        }
        if let Ok(about) = crate::studio_help::shot_about() {
            window.set_size(slint::PhysicalSize::new(420, 520));
            let _ = about.show();
            let w = grown(&window, (420, 520)).0;
            // 照內容的高出圖（和實際打開的視窗一樣）
            let h = about.get_fit_height().ceil() as u32;
            window.set_size(slint::PhysicalSize::new(w, h));
            let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                &format!("help-about-{code}"),
                format!("關於（{lang}）"),
                w,
                h,
                &rgb,
            );
            let _ = about.hide();
        }
        // Studio 的新增軌（和 Qt 版 tracks.py 的 TrackDialog 並排）
        for (role, key) in [
            (karastella_core::ir::TrackRole::Translation, "translation"),
            (karastella_core::ir::TrackRole::Romanization, "romanization"),
            (karastella_core::ir::TrackRole::Simultaneous, "simultaneous"),
        ] {
            if let Some(tk) = crate::blueprint::track_add_sample(role)
                && let Some(d) = tk.track_dialog()
            {
                let (w, h) = (520, 420);
                window.set_size(slint::PhysicalSize::new(w, h));
                let _ = d.show();
                let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                save(
                    &out,
                    &mut shots,
                    &format!("track-add-{key}-{code}"),
                    format!("新增軌（{key}）：做好的（{lang}）"),
                    w,
                    h,
                    &rgb,
                );
                let _ = d.hide();
            }
        }
        // Studio 的軌設定、刪除目前軌（和 Qt 版並排）
        if let Some(tk) = crate::blueprint::track_current_sample(0)
            && let Some(d) = tk.track_dialog()
        {
            let (w, h) = (520, 420);
            window.set_size(slint::PhysicalSize::new(w, h));
            let _ = d.show();
            let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                &format!("track-settings-{code}"),
                format!("軌設定：做好的（{lang}）"),
                w,
                h,
                &rgb,
            );
            let _ = d.hide();
        }
        if let Some(tk) = crate::blueprint::track_current_sample(1)
            && let Some(d) = tk.delete_dialog()
        {
            let (w, h) = (520, 260);
            window.set_size(slint::PhysicalSize::new(w, h));
            let _ = d.show();
            let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                &format!("track-delete-{code}"),
                format!("刪除目前軌：做好的（{lang}）"),
                w,
                h,
                &rgb,
            );
            let _ = d.hide();
        }
        if let Some(tk) = crate::blueprint::track_current_sample(2)
            && let Some(d) = tk.pair_dialog()
        {
            let (w, h) = (520, 420);
            window.set_size(slint::PhysicalSize::new(w, h));
            let _ = d.show();
            let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                &format!("track-pair-{code}"),
                format!("配對到行：做好的（{lang}）"),
                w,
                h,
                &rgb,
            );
            let _ = d.hide();
        }
        // Studio 的輸入整行假名、輸入ルビ（和 Qt 版並排）
        for ruby in [false, true] {
            let Some(r) = crate::blueprint::reading_sample(ruby) else {
                continue;
            };
            let (kana, rb) = r.dialogs();
            let (w, h) = (640, 460);
            window.set_size(slint::PhysicalSize::new(w, h));
            let name = if ruby {
                "reading-ruby"
            } else {
                "reading-kanaline"
            };
            let shown = if ruby {
                rb.as_ref().map(|d| d.show().is_ok())
            } else {
                kana.as_ref().map(|d| d.show().is_ok())
            };
            if shown == Some(true) {
                let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                save(
                    &out,
                    &mut shots,
                    &format!("{name}-{code}"),
                    format!("{name}：做好的（{lang}）"),
                    w,
                    h,
                    &rgb,
                );
            }
            if let Some(d) = kana {
                let _ = d.hide();
            }
            if let Some(d) = rb {
                let _ = d.hide();
            }
        }
        // Studio 的分割行切在跨單位ルビ中間（和 Qt 版 lineops.py 的 CrossReadingDialog 並排）
        // 樣本：一份跨兩個單位的ルビ「はるさめ」，四個字都有時間
        if let Ok(d) = crate::studio_reading::open_cross_reading(
            &crate::studio_reading::Crossing {
                mode: crate::studio_reading::CrossMode::Split,
                text: "はるさめ".into(),
                chars: 4,
                times: 4,
                timed: vec![0, 1, 2, 3],
                shared: true,
            },
            |_c| {},
        ) {
            let (w, h) = (640, 320);
            window.set_size(slint::PhysicalSize::new(w, h));
            let _ = d.show();
            let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                &format!("reading-cross-{code}"),
                format!("分割行切在跨單位ルビ中間：做好的（{lang}）"),
                w,
                h,
                &rgb,
            );
            let _ = d.hide();
        }
        // Studio 的編輯演唱者（含選色器；和 Qt 版 marks.py 的 SingerDialog、colorpicker.py 並排）
        if let Some(m) = crate::blueprint::singer_edit_sample()
            && let Some(d) = m.edit_dialog()
        {
            let (w, h) = (560, 520);
            window.set_size(slint::PhysicalSize::new(w, h));
            let _ = d.show();
            let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                &format!("singer-edit-{code}"),
                format!("編輯演唱者：做好的（{lang}）"),
                w,
                h,
                &rgb,
            );
            // 選色打開（Qt 版 colorpicker.py 並排：singer-qt-color-*）
            d.invoke_open_picker();
            let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                &format!("singer-color-{code}"),
                format!("編輯演唱者的選色：做好的（{lang}）"),
                w,
                h,
                &rgb,
            );
            let _ = d.hide();
        }
        // Studio 的編輯曲目資訊（Qt 版 metainfo.py 的 MetaDialog）
        if let Some(m) = crate::blueprint::meta_impl_sample()
            && let Some(d) = m.edit_dialog()
        {
            let (w, h) = (760, 620);
            window.set_size(slint::PhysicalSize::new(w, h));
            let _ = d.show();
            let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                &format!("meta-impl-{code}"),
                format!("編輯曲目資訊：做好的（{lang}）"),
                w,
                h,
                &rgb,
            );
            let _ = d.hide();
        }
        // Studio 的同曲多版本對齊：兩群、第一群三個版本
        if let Ok(d) = crate::studio_align::shot_dialog() {
            let (w, h) = (900, 600);
            window.set_size(slint::PhysicalSize::new(w, h));
            let _ = d.show();
            let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                &format!("align-{code}"),
                format!("同曲多版本對齊（{lang}）"),
                w,
                h,
                &rgb,
            );
            let _ = d.hide();
        }
        // Studio 的批次轉換：樣本已填好
        if let Ok(d) = crate::studio_batch::shot_dialog() {
            let (w, h) = (760, 560);
            window.set_size(slint::PhysicalSize::new(w, h));
            let _ = d.show();
            let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                &format!("batch-{code}"),
                format!("批次轉換（{lang}）"),
                w,
                h,
                &rgb,
            );
            let _ = d.hide();
        }
        // 空狀態（記憶 empty-state-always：表格沒有資料時要有灰字、不縮到只剩表頭）：批次轉換（選項頁的清單見 options-audio）
        if let Ok(d) = crate::studio_batch::shot_dialog() {
            d.set_rows(slint::ModelRc::default());
            let (w, h) = (760, 560);
            window.set_size(slint::PhysicalSize::new(w, h));
            let _ = d.show();
            let (w, h) = grown(&window, (w, h));
            let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                &format!("empty-batch-{code}"),
                format!("批次轉換：沒有檔案（{lang}）"),
                w,
                h,
                &rgb,
            );
            let _ = d.hide();
        }
        // Studio 的批次整理曲目資訊：同一個對話框的整理模式
        // Studio 的以指定方式重新開啟：合成的兩行 Shift_JIS 歌詞，開成「指定編碼」
        {
            let mut sjis: Vec<u8> = Vec::new();
            sjis.extend_from_slice(b"[00:05.00]");
            sjis.extend_from_slice(&[0x8F, 0x74, 0x82, 0xCC, 0x89, 0x4A]); // 春の雨
            sjis.extend_from_slice(b"\r\n[00:08.00]");
            sjis.extend_from_slice(&[0x94, 0x92, 0x82, 0xA2, 0x8E, 0x50]); // 白い傘
            sjis.extend_from_slice(b"\r\n");
            if out.write("reopen-sample.lrc", &sjis).is_ok() {
                let path = out.dir.join("reopen-sample.lrc");
                for (mode, tag) in [
                    (crate::studio_reopen::Mode::Encoding, "encoding"),
                    (crate::studio_reopen::Mode::Format, "format"),
                ] {
                    if let Ok((_r, d)) = crate::studio_reopen::Reopen::shot(&path, mode) {
                        let (w, h) = (640, 520);
                        window.set_size(slint::PhysicalSize::new(w, h));
                        let _ = d.show();
                        let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                        save(
                            &out,
                            &mut shots,
                            &format!("reopen-{tag}-{code}"),
                            format!("以指定方式重新開啟：{tag}（{lang}）"),
                            w,
                            h,
                            &rgb,
                        );
                        let _ = d.hide();
                    }
                }
            }
        }
        if let Ok(d) = crate::studio_batch::shot_meta_dialog() {
            let (w, h) = (760, 720);
            window.set_size(slint::PhysicalSize::new(w, h));
            let _ = d.show();
            let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                &format!("batch-meta-{code}"),
                format!("批次整理曲目資訊（{lang}）"),
                w,
                h,
                &rgb,
            );
            let _ = d.hide();
        }
        // Studio 的崩潰後復原；第二張是捨棄前的確認
        for (asking, name, what) in [
            (false, "bp-recovery", "崩潰後復原"),
            (true, "bp-recovery-ask", "崩潰後復原：捨棄前的確認"),
        ] {
            if let Some(d) = crate::blueprint::recovery_sample(code, asking) {
                let (w, h) = (560, if asking { 380 } else { 300 });
                window.set_size(slint::PhysicalSize::new(w, h));
                let _ = d.show();
                let (w, h) = grown(&window, (w, h));
                let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                save(
                    &out,
                    &mut shots,
                    &format!("{name}-{code}"),
                    format!("藍圖：{what}（{lang}）"),
                    w,
                    h,
                    &rgb,
                );
                let _ = d.hide();
            }
        }
        // 做完的崩潰後復原（完成後和藍圖對照）：實際的清單（樣本照藍圖），和上面的藍圖並排
        for (asking, name, what) in [
            (false, "recovery", "崩潰後復原"),
            (true, "recovery-ask", "崩潰後復原：捨棄前的確認"),
        ] {
            // 樣本的工作目錄放在出圖資料夾裡（經沙箱建）
            let dir = out.dir.join("samples").join("recovery");
            let _ = out.sb.create_dir_all(&dir);
            if let Some(d) = crate::studio_recovery::shot_dialog(&dir, asking) {
                let (w, h) = (560, if asking { 380 } else { 300 });
                window.set_size(slint::PhysicalSize::new(w, h));
                let (w, h) = grown(&window, (w, h));
                let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                save(
                    &out,
                    &mut shots,
                    &format!("{name}-{code}"),
                    format!("做完：{what}（{lang}）"),
                    w,
                    h,
                    &rgb,
                );
                let _ = d.dlg.hide();
            }
        }
        // Studio 的慣例 Profile 管理；第二張是刪除前的確認
        for (asking, name, what) in [
            (false, "bp-profiles", "慣例 Profile 管理"),
            (true, "bp-profiles-ask", "慣例 Profile 管理：刪除前的確認"),
        ] {
            if let Some(d) = crate::blueprint::profiles_sample(asking) {
                // 寬度和 Qt 版一樣照按鈕撐（Qt 版出圖：中 541、日 597、英 532）
                let w = match *code {
                    "ja" => 600,
                    _ => 545,
                };
                let h = if asking { 420 } else { 360 };
                window.set_size(slint::PhysicalSize::new(w, h));
                let _ = d.show();
                let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                save(
                    &out,
                    &mut shots,
                    &format!("{name}-{code}"),
                    format!("藍圖：{what}（{lang}）"),
                    w,
                    h,
                    &rgb,
                );
                let _ = d.hide();
            }
        }
        // 做完的慣例 Profile 管理（完成後和藍圖對照）：實際的對話框（設定檔照藍圖的樣本），和上面的藍圖並排
        for (asking, name, what) in [
            (false, "profiles", "慣例 Profile 管理"),
            (true, "profiles-ask", "慣例 Profile 管理：刪除前的確認"),
        ] {
            // 樣本的設定資料夾放在出圖資料夾裡（經沙箱建）
            let dir = out.dir.join("samples").join("profiles");
            let _ = out.sb.create_dir_all(&dir);
            if let Some(p) = crate::studio_profiles::shot_manage(&dir, asking) {
                let w = match *code {
                    "ja" => 600,
                    _ => 545,
                };
                let h = if asking { 420 } else { 360 };
                window.set_size(slint::PhysicalSize::new(w, h));
                let (w, h) = grown(&window, (w, h));
                let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                save(
                    &out,
                    &mut shots,
                    &format!("{name}-{code}"),
                    format!("做完：{what}（{lang}）"),
                    w,
                    h,
                    &rgb,
                );
                p.hide_all();
            }
        }
        // Studio 的選項：14 頁（空設定、沒有文件）
        for page in [
            "general",
            "appearance",
            "output",
            "editor",
            "tap",
            "timing",
            "conventions",
            "metadata",
            "privacy",
            "reminders",
            "audio",
            "discovery",
            "plugins",
            "lyrics",
        ] {
            if let Some(d) = crate::studio_options::sample(page) {
                let (w, h) = (860, 600);
                window.set_size(slint::PhysicalSize::new(w, h));
                let _ = d.dlg.show();
                let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                save(
                    &out,
                    &mut shots,
                    &format!("options-{page}-{code}"),
                    format!("選項：{page}（{lang}）"),
                    w,
                    h,
                    &rgb,
                );
                let _ = d.dlg.hide();
            }
        }
        // 藍圖（讀音自動推測，auto-reading §5 第 5 條）：選項「編輯」頁最後多辭典與「我的讀音表」
        if *code == "zh"
            && let Some(d) = crate::studio_options::sample("editor")
        {
            let (w, h) = (860, 1000);
            window.set_size(slint::PhysicalSize::new(w, h));
            d.blueprint_reading();
            let _ = d.dlg.show();
            let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                "bp-auto-reading-options",
                "藍圖：自動推測讀音（選項「編輯」頁）".to_string(),
                w,
                h,
                &rgb,
            );
            let _ = d.dlg.hide();
        }
        // 實作（完成後和藍圖對照）：正式的「編輯」頁（沒有設定資料夾的樣本：只寫所有歌共用），和藍圖同大小並排
        if *code == "zh"
            && let Some(d) = crate::studio_options::sample("editor")
        {
            let (w, h) = (860, 1000);
            window.set_size(slint::PhysicalSize::new(w, h));
            let _ = d.dlg.show();
            let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                "studio-auto-reading-options",
                "自動推測讀音（選項「編輯」頁，實作）".to_string(),
                w,
                h,
                &rgb,
            );
            let _ = d.dlg.hide();
        }
        // 藍圖：選項「外觀」頁補上即時預覽與時間軸的七項（和 Qt 版同大小並排）
        if *code == "zh"
            && let Some(d) = crate::studio_options::sample("appearance")
        {
            let (w, h) = (960, 760);
            window.set_size(slint::PhysicalSize::new(w, h));
            d.blueprint_appearance();
            let _ = d.dlg.show();
            let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                "bp-options-appearance",
                "藍圖：選項「外觀」頁（預覽與時間軸）".to_string(),
                w,
                h,
                &rgb,
            );
            let _ = d.dlg.hide();
        }
        // 快速打點（全螢幕；quick-tap §2.1）：編輯器真的畫面，歌詞是合成的句子。筆電的大小每種語言各一張（按鈕放不放得下）
        let quick: &[(&str, &str, (u32, u32), bool)] = &[
            ("", "1920×1080", (1920, 1080), false),
            ("-dark", "深色", (1920, 1080), false),
            ("-pad", "用手把時", (1920, 1080), true),
            ("-kana", "照全假名打點，重來之後", (1920, 1080), false),
        ];
        let small = [("-small", "筆電 1366×768", (1366, 768), false)];
        for (tag, cap, (w, h), pad) in quick.iter().filter(|_| *code == "zh").copied().chain(small)
        {
            use slint::language::ColorScheme;
            use slint::private_unstable_api::re_exports::WindowInner;
            let song = if tag == "-kana" {
                crate::blueprint_android::qtap_song_kana()
            } else {
                crate::blueprint_android::qtap_song()
            };
            let Some(ui) =
                song.and_then(|t| crate::studio_quick::sample(Rc::new(t), "01 樣本曲 A", pad))
            else {
                continue;
            };
            window.set_size(slint::PhysicalSize::new(w, h));
            let _ = ui.show();
            let ctx = WindowInner::from_pub(&window).context();
            let dark = tag == "-dark";
            if dark {
                ctx.set_color_scheme(ColorScheme::Dark);
            }
            let rgb = if dark {
                grab_settled(&window, w, h, [0x1c, 0x1c, 0x1c])
            } else {
                grab(&window, w, h, [0xf3, 0xf3, 0xf3])
            };
            if dark {
                ctx.set_color_scheme(ColorScheme::Unknown);
            }
            save(
                &out,
                &mut shots,
                &format!("studio-quick-{code}{tag}"),
                format!("快速打點（全螢幕，{cap}；{lang}）"),
                w,
                h,
                &rgb,
            );
            let _ = ui.hide();
        }
        // 手把按鍵、手把的延遲校正（quick-tap §3）
        if let Some(d) = crate::studio_gamepad::sample() {
            let (w, h) = (760, 560);
            window.set_size(slint::PhysicalSize::new(w, h));
            let _ = d.dlg.show();
            let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                &format!("studio-gamepad-keys-{code}"),
                format!("手把按鍵（{lang}）"),
                w,
                h,
                &rgb,
            );
            let _ = d.dlg.hide();
        }
        if let Ok(d) = crate::StudioCalibrationDialog::new() {
            use karastella_core::pad::{Action, PadMap};
            crate::calibration::dialog_texts(&d);
            let keys = crate::studio_gamepad::keys_text(PadMap::default().keys(Action::Stamp));
            crate::calibration::pad_texts(&d, &keys);
            d.set_result(crate::calibration::pad_result_text(Some(-18.0)).into());
            d.set_can_apply(true);
            let (w, h) = (560, 380);
            window.set_size(slint::PhysicalSize::new(w, h));
            let _ = d.show();
            let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                &format!("studio-gamepad-calibration-{code}"),
                format!("手把的延遲校正（{lang}）"),
                w,
                h,
                &rgb,
            );
            let _ = d.hide();
        }
        // 藍圖：開檔時的辨識結果（和 Qt 版同大小並排；樣本在 blueprint::recog_results_sample）
        if *code == "zh"
            && let Some(d) = crate::blueprint::recog_results_sample()
        {
            let (w, h) = (860, 480);
            window.set_size(slint::PhysicalSize::new(w, h));
            let _ = d.show();
            let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                "bp-recog-results",
                "藍圖：開檔時的辨識結果".to_string(),
                w,
                h,
                &rgb,
            );
            let _ = d.hide();
        }
        // 藍圖：依慣例辨識的預覽（和 Qt 版同大小並排）
        if *code == "zh"
            && let Some(d) = crate::blueprint::convention_preview_sample()
        {
            let (w, h) = (860, 480);
            window.set_size(slint::PhysicalSize::new(w, h));
            let _ = d.show();
            let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                "bp-convention-preview",
                "藍圖：依慣例辨識的預覽".to_string(),
                w,
                h,
                &rgb,
            );
            let _ = d.hide();
        }
        // 依慣例辨識的預覽，真的文件一鍵還原後再辨識（和藍圖 bp-convention-preview 並排）
        if *code == "zh"
            && let Some(d) = crate::studio_recog_results::convention_shot()
        {
            let (w, h) = (860, 480);
            window.set_size(slint::PhysicalSize::new(w, h));
            let _ = d.dlg.show();
            let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                "convention-preview",
                "依慣例辨識的預覽（實作）".to_string(),
                w,
                h,
                &rgb,
            );
            let _ = d.dlg.hide();
        }
        // 藍圖（讀音自動推測，docs/design/auto-reading.md §2.2）：預覽對話框
        if *code == "zh"
            && let Some(d) = crate::blueprint::auto_reading_sample()
        {
            let (w, h) = (860, 520);
            window.set_size(slint::PhysicalSize::new(w, h));
            let _ = d.show();
            let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                "bp-auto-reading",
                "藍圖：自動推測讀音（預覽）".to_string(),
                w,
                h,
                &rgb,
            );
            let _ = d.hide();
        }
        // 實作（完成後和藍圖對照）：真的照合成的句子推一次（要辭典；沒有時略過），和藍圖 bp-auto-reading、Qt 版並排
        if *code == "zh"
            && let Some(d) = crate::studio_autoread::shot_dialog(
                "[00:01.00]海を見る
[00:03.00]山の星屑
[00:05.00]明日の宇宙
[00:07.00]煌めく夜
",
            )
        {
            let (w, h) = (860, 520);
            window.set_size(slint::PhysicalSize::new(w, h));
            let _ = d.show();
            let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                "studio-auto-reading",
                "自動推測讀音（預覽，實作）".to_string(),
                w,
                h,
                &rgb,
            );
            let _ = d.hide();
        }
        // 實作（PV-451）：依慣例辨識的預覽裡認不出的成對行的分類下拉（和 Qt 版並排）
        if *code == "zh"
            && let Some(d) = crate::studio_recog_results::convention_choice_shot()
        {
            let (w, h) = (860, 480);
            window.set_size(slint::PhysicalSize::new(w, h));
            let _ = d.dlg.show();
            let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                "convention-choice",
                "依慣例辨識的預覽：認不出的行選分類（實作）".to_string(),
                w,
                h,
                &rgb,
            );
            let _ = d.dlg.hide();
        }
        // 實作：辨識結果的清單有鍵盤焦點、目前這一列是第一項（↑↓ 移動、Enter 跳至、Space 切換、Menu 鍵選單）
        if *code == "zh"
            && let Some(d) = crate::blueprint::recog_results_sample()
        {
            let (w, h) = (860, 480);
            window.set_size(slint::PhysicalSize::new(w, h));
            d.set_menu_text(crate::studio_recog_results::menu_text());
            let _ = d.show();
            d.set_current(2);
            d.invoke_focus_list();
            let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                "recog-results-current",
                "開檔時的辨識結果：清單有焦點、目前這一列".to_string(),
                w,
                h,
                &rgb,
            );
            let _ = d.hide();
        }
        // 藍圖：指定每組的角色（和 Qt 版並排；樣本在 blueprint::roles_sample）
        if *code == "zh"
            && let Some(d) = crate::blueprint::roles_sample()
        {
            let (w, h) = (640, 300);
            window.set_size(slint::PhysicalSize::new(w, h));
            let _ = d.show();
            let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                "bp-roles",
                "藍圖：指定每組的角色".to_string(),
                w,
                h,
                &rgb,
            );
            let _ = d.hide();
        }
        // 藍圖：管理演唱者的自動配色（和 Qt 版並排；樣本在 blueprint::singers_sample）
        if *code == "zh" {
            for (auto, name, label) in [
                (false, "singers-now", "管理演唱者：現在的樣子"),
                (true, "bp-singers-auto", "藍圖：管理演唱者的自動配色"),
            ] {
                if let Some(d) = crate::blueprint::singers_sample(auto) {
                    let (w, h) = (680, 330);
                    window.set_size(slint::PhysicalSize::new(w, h));
                    let _ = d.show();
                    let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                    save(&out, &mut shots, name, label.to_string(), w, h, &rgb);
                    let _ = d.hide();
                }
            }
            // 和 Qt 版一樣的四欄表格（第二版藍圖）
            if let Some(d) = crate::blueprint::singers_table_sample() {
                let (w, h) = (680, 330);
                window.set_size(slint::PhysicalSize::new(w, h));
                let _ = d.show();
                let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                save(
                    &out,
                    &mut shots,
                    "bp-singers-table",
                    "藍圖：管理演唱者改成四欄表格".to_string(),
                    w,
                    h,
                    &rgb,
                );
                let _ = d.hide();
            }
            // Rust 版慣用輸出設定的藍圖（和 Qt 版並排）
            if let Some(d) = crate::blueprint::export_habit_sample() {
                let (w, h) = (640, 720);
                window.set_size(slint::PhysicalSize::new(w, h));
                let _ = d.show();
                let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                save(
                    &out,
                    &mut shots,
                    "bp-export-habit",
                    "藍圖：匯出對話框的慣用輸出設定".to_string(),
                    w,
                    h,
                    &rgb,
                );
                let _ = d.hide();
            }
            // 一次只建一個對話框（共用同一個出圖視窗：先建的會被後建的蓋掉）
            type Confirm = fn() -> Option<crate::StudioTrackDeleteDialog>;
            let confirms: [(&str, &str, Confirm); 2] = [
                (
                    "bp-export-store",
                    "藍圖：存成慣用設定的確認",
                    crate::blueprint::export_store_confirm_sample,
                ),
                (
                    "bp-options-reset-confirm",
                    "藍圖：還原這一頁的確認",
                    crate::blueprint::options_reset_confirm_sample,
                ),
            ];
            for (name, label, make) in confirms {
                if let Some(d) = make() {
                    let (w, h) = (520, 260);
                    window.set_size(slint::PhysicalSize::new(w, h));
                    let _ = d.show();
                    let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                    save(&out, &mut shots, name, label.to_string(), w, h, &rgb);
                    let _ = d.hide();
                }
            }
            if let Some(d) = crate::blueprint::options_reset_sample() {
                let (w, h) = (860, 600);
                window.set_size(slint::PhysicalSize::new(w, h));
                let _ = d.dlg.show();
                // 頁首說明：正式程式的輸出頁已有
                let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                save(
                    &out,
                    &mut shots,
                    "bp-options-reset",
                    "藍圖：選項「輸出」頁的還原".to_string(),
                    w,
                    h,
                    &rgb,
                );
                let _ = d.dlg.hide();
            }
            // Rust 版擴充外掛的藍圖（和 Qt 版同大小並排）
            if let Some(d) = crate::blueprint::plugins_sample() {
                let (w, h) = (820, 520);
                window.set_size(slint::PhysicalSize::new(w, h));
                let _ = d.show();
                let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                save(
                    &out,
                    &mut shots,
                    "bp-plugins",
                    "藍圖：擴充外掛".to_string(),
                    w,
                    h,
                    &rgb,
                );
                let _ = d.hide();
            }
            // 做好的擴充外掛（完成後和藍圖對照；PV-416）：真的掃 cargo xtask check 排好的範例外掛（target/examples/extensions），
            // 所在位置換成相對的寫法（圖上不放本機路徑）
            {
                // 執行檔在 target/<設定>/，旁邊就是 target/examples（不寫死來源資料夾：發行的執行檔不帶本機路徑）
                let examples = std::env::current_exe()
                    .ok()
                    .and_then(|p| Some(p.parent()?.parent()?.join("examples")))
                    .unwrap_or_default();
                if examples.join("extensions").is_dir()
                    && let Some(d) = crate::studio_plugins::open(crate::studio_plugins::Host {
                        config: None,
                        workdir: None,
                        program_dir: Some(examples),
                    })
                {
                    use slint::Model;
                    let rows: Vec<crate::PluginRow> = (0..d.dlg.get_rows().row_count())
                        .filter_map(|i| d.dlg.get_rows().row_data(i))
                        .map(|mut r| {
                            let name = r
                                .folder
                                .rsplit(['\\', '/'])
                                .next()
                                .unwrap_or("")
                                .to_string();
                            r.folder = format!("extensions\\{name}").into();
                            r
                        })
                        .collect();
                    d.dlg
                        .set_rows(slint::ModelRc::new(slint::VecModel::from(rows)));
                    let (w, h) = (820, 520);
                    window.set_size(slint::PhysicalSize::new(w, h));
                    let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                    save(
                        &out,
                        &mut shots,
                        "plugins-impl",
                        "做好的：擴充外掛（範例外掛）".to_string(),
                        w,
                        h,
                        &rgb,
                    );
                    let _ = d.dlg.hide();
                }
            }
            // 做好的（完成後和藍圖對照）：走真的管理演唱者，和藍圖 bp-singers-table、Qt 版 singers-impl 並排
            if let Some(m) = crate::blueprint::singers_impl_sample()
                && let Some(d) = m.manage_dialog()
            {
                let (w, h) = (680, 330);
                window.set_size(slint::PhysicalSize::new(w, h));
                let _ = d.show();
                let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
                save(
                    &out,
                    &mut shots,
                    "singers-impl",
                    "管理演唱者：做好的四欄表格".to_string(),
                    w,
                    h,
                    &rgb,
                );
                let _ = d.hide();
            }
        }
        // 第一次啟動的說明（樣本：偵測結果是假的、沒有工作目錄時的樣子）
        if let Ok(wl) = crate::LyricsWelcome::new() {
            crate::welcome::fill(&wl, &crate::welcome::Facts::sample());
            let (w, h) = (720, 640);
            window.set_size(slint::PhysicalSize::new(w, h));
            let _ = wl.show();
            let rgb = grab(&window, w, h, [0xf3, 0xf3, 0xf3]);
            save(
                &out,
                &mut shots,
                &format!("welcome-{code}"),
                format!("第一次啟動的說明（{lang}）"),
                w,
                h,
                &rgb,
            );
            let _ = wl.hide();
        }
        if *code == "zh" {
            android_stack_shots(&window, &out, &mut shots, &mut android_failed);
        }
    }
    crate::select_language(None);
    let mut failed = android_failed;
    lyrics_shots(&window, &out, &mut shots, &mut failed);
    android_settings_shots(&window, &out, &mut shots);
    bleed_shots(&window, &out, &mut shots, &mut failed);
    edge_probe_shots(&window, &out, &mut shots, &mut failed);
    scale_shots(&window, &out, &mut shots, &mut failed);
    plate_ruby_shots(&window, &out, &mut shots);
    drop(warm);
    failed.extend(LOW.with(RefCell::take));
    if let Ok(m) = crate::TR_MISSING.lock() {
        failed.extend(m.iter().map(|s| format!("沒有翻譯：{s}")));
    }
    // 並排看的頁面
    let mut html = String::from(
        "<!doctype html><meta charset=utf-8><title>ui-shots</title><style>body{font:14px sans-serif;background:#222;color:#eee}figure{display:inline-block;margin:8px;vertical-align:top}img{border:1px solid #555;max-width:100%}</style>\n",
    );
    for s in &shots {
        let _ = writeln!(
            html,
            "<figure><img src=\"{}\"><figcaption>{}</figcaption></figure>",
            s.file, s.caption
        );
    }
    if let Err(e) = out.write("index.html", html.as_bytes()) {
        println!("寫不出 index.html：{e}");
    }
    (shots.len(), failed)
}
