//! 桌面歌詞的 Rust 版和 Qt 版比：同一份樣本、同一組時刻，Slint 畫進記憶體（軟體繪製器，
//! 不開視窗、不碰螢幕），量每一條有字的橫帶（字的上下左右、已唱顏色的右緣），連同那一刻的顯示視圖（JSON 第 2 版，
//! 和 Qt 版渲染模組吃的同一種）寫成一個 JSON，給比對兩版畫面的腳本用。
//!
//! 用法：`cargo run --release --bin r1-dump -- <輸出.json> [歌詞.lrc]`（沒給歌詞時用內建的合成樣本 0.9～5.4 秒；給了的話從第一個字前 0.5 秒起 20 秒）。

use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Duration;

use karastella_core::display::{Display, Options};
use karastella_core::formats::{read::ReadOptions, read_as, sniff};
use karastella_core::project::ReadingDisplay;
use karastella_ui_slint::{LyricsView, PLATFORM, installed_families};
use karastella_view::fonts::FontTable;
use slint::ComponentHandle;
use slint::platform::software_renderer::{
    MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType,
};
use slint::platform::{Platform, WindowAdapter};

const W: u32 = 900;
const H: u32 = 260;

/// 合成的樣本（不是任何歌）：漢字帶ルビ、假名、拉丁字母混排，兩行。
const SAMPLE: &str = "@Ruby1=言,こと\n[00:01.00]<00:01.00>言<00:01.50>の<00:01.90>葉<00:02.50> <00:02.60>Lyrics<00:03.60>\n[00:04.00]<00:04.00>う<00:04.40>た<00:04.80>を<00:05.20>\n";

thread_local! {
    static CLOCK: Cell<Duration> = const { Cell::new(Duration::ZERO) };
}

struct P {
    window: Rc<MinimalSoftwareWindow>,
}

impl Platform for P {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.window.clone())
    }
    fn duration_since_start(&self) -> Duration {
        CLOCK.with(Cell::get)
    }
}

/// 一條有字的橫帶。
#[derive(serde::Serialize)]
struct Band {
    top: u32,
    bottom: u32,
    left: u32,
    right: u32,
    sung_right: Option<u32>,
}

fn is_sung(p: PremultipliedRgbaColor) -> bool {
    let near = |a: u8, b: u8| a.abs_diff(b) < 48;
    near(p.red, 0x40) && near(p.green, 0xb0) && near(p.blue, 0xff)
}

fn is_ink(p: PremultipliedRgbaColor) -> bool {
    (p.red > 0xa0 && p.green > 0xa0 && p.blue > 0xa0) || is_sung(p)
}

fn bands(buf: &[PremultipliedRgbaColor]) -> Vec<Band> {
    let mut out: Vec<Band> = Vec::new();
    let mut open = false;
    for y in 0..H {
        let row = &buf[(y * W) as usize..((y + 1) * W) as usize];
        let ink: Vec<u32> = (0..W).filter(|x| is_ink(row[*x as usize])).collect();
        if ink.is_empty() {
            open = false;
            continue;
        }
        let sung = (0..W).filter(|x| is_sung(row[*x as usize])).max();
        let (l, r) = (ink[0], ink[ink.len() - 1]);
        match (open, out.last_mut()) {
            (true, Some(b)) => {
                b.bottom = y;
                b.left = b.left.min(l);
                b.right = b.right.max(r);
                b.sung_right = match (b.sung_right, sung) {
                    (Some(a), Some(c)) => Some(a.max(c)),
                    (a, c) => a.or(c),
                };
            }
            _ => out.push(Band {
                top: y,
                bottom: y,
                left: l,
                right: r,
                sung_right: sung,
            }),
        }
        open = true;
    }
    out
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let out_path = args.next().ok_or("要給輸出的 JSON 路徑")?;
    let lyrics_arg = args.next();
    let custom = lyrics_arg.is_some();
    let lyrics = match lyrics_arg {
        Some(p) => karastella_core::sandbox::read_any(std::path::Path::new(&p), 4 << 20)
            .map_err(|e| format!("讀不到歌詞檔：{e:?}"))?,
        None => SAMPLE.as_bytes().to_vec(),
    };
    let format = sniff::detect(&lyrics, "lrc")
        .format
        .ok_or("認不出歌詞的格式")?;
    let doc = read_as(format, &lyrics, &ReadOptions::default())
        .ok_or("這個格式還不能讀")?
        .map_err(|e| format!("{}：{}", e.code, e.message))?
        .document;
    let display = Display::build(
        &doc,
        &Options {
            reading: ReadingDisplay::Ruby,
            ..Options::default()
        },
    );

    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(P {
        window: window.clone(),
    }))
    .map_err(|e| format!("{e:?}"))?;
    window.set_size(slint::PhysicalSize::new(W, H));
    let look = karastella_view::look::look(None);
    let fonts = FontTable::new(&BTreeMap::new(), &installed_families(), PLATFORM);
    // 量字（和 Rust 版桌面歌詞一樣，ルビ照量好的寬排）
    let mut measurer = karastella_ui_slint::Measurer::default();
    let ui = LyricsView::new()?;
    // 這裡的時間由測試直接給、每一格都要重算（播放中的那條路）
    ui.set_playing(true);
    // 和 Qt 版的預覽一樣從上往下排
    ui.set_align_bottom(false);
    ui.set_side_left(karastella_ui_slint::side_bleed(&look, -1.0));
    ui.set_side_right(karastella_ui_slint::side_bleed(&look, 1.0));
    let now = Rc::new(Cell::new(0.0f32));
    let n2 = now.clone();
    ui.on_lyric_time(move |_| n2.get());
    ui.show()?;

    // 比哪一段：內建樣本 0.9～5.4 秒每 100 ms；給了歌詞檔時從第一個有時間的字前 0.5 秒起 20 秒、每 200 ms
    let first_ms = doc
        .tracks
        .iter()
        .flat_map(|tr| tr.lines.iter())
        .flat_map(|l| {
            l.words
                .iter()
                .filter_map(|w| w.start.map(|m| i64::from(m.get())))
        })
        .min()
        .unwrap_or(0);
    let (from, to, step) = if custom {
        let a = (first_ms - 500).max(0);
        (a, a + 20_000, 200)
    } else {
        (900, 5_400, 100)
    };
    let mut frames = Vec::new();
    let mut t = from;
    while t <= to {
        let scene = display.scene_at(t);
        now.set(t as f32);
        let rows = karastella_ui_slint::rows_measured(&scene, &look, &fonts, &mut measurer);
        ui.set_rows(Rc::new(slint::VecModel::from(rows)).into());
        let mut buf = vec![PremultipliedRgbaColor::default(); (W * H) as usize];
        for _ in 0..2 {
            CLOCK.with(|c| c.set(c.get() + Duration::from_millis(16)));
            slint::platform::update_timers_and_animations();
            window.request_redraw();
            window.draw_if_needed(|r| {
                r.render(&mut buf, W as usize);
            });
        }
        frames.push(serde_json::json!({
            "t": t,
            "scene": serde_json::to_value(&scene)?,
            "bands": bands(&buf),
        }));
        t += step;
    }
    let first = |f: karastella_core::fontrun::Font| fonts.families(f).first().cloned();
    let doc = serde_json::json!({
        "w": W,
        "h": H,
        "fonts": { "ja": first(karastella_core::fontrun::Font::Ja), "latin": first(karastella_core::fontrun::Font::Latin) },
        "frames": frames,
    });
    // 寫檔經核心的沙箱：工作目錄＝目前的資料夾（輸出要在它底下）
    let cwd = std::env::current_dir()?;
    let sb =
        karastella_core::sandbox::Sandbox::open(&cwd, &karastella_core::sandbox::Policy::default())
            .map_err(|e| format!("{e:?}"))?;
    let out = cwd.join(&out_path);
    if let Some(dir) = out.parent() {
        sb.create_dir_all(dir).map_err(|e| format!("{e:?}"))?;
    }
    sb.write_atomic(&out, &serde_json::to_vec_pretty(&doc)?)
        .map_err(|e| format!("寫不了 {}：{e:?}", out.display()))?;
    println!("寫好 {out_path}（{} 格）", frames_len(&doc));
    ui.hide().ok();
    Ok(())
}

fn frames_len(doc: &serde_json::Value) -> usize {
    doc["frames"].as_array().map_or(0, Vec::len)
}
