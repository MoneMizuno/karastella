//! 平板上打點的畫面接線——打點面板的狀態、蓋章、播放、進出畫面、存檔與分享、
//! 自動存、延遲校正、循環目前行、播放速度。打點的規則在核心（`karastella_core::edit::Session`，經 `crate::tapping::Tapper`）；
//! 這裡只把畫面的回呼接到它、把結果畫回去。

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use karastella_audio::player::{Command, Player};
use karastella_core::display::Display;
use karastella_view::follow::State;
use slint::ComponentHandle;

use crate::{LyricsTimeline, LyricsView, SharedPresenter};

/// `wire` 要用的東西（示範的 `run` 準備好交過來）。
pub(crate) struct Context<'a, N: Fn() -> f64 + Copy + 'static> {
    pub ui: &'a LyricsView,
    pub player: &'a Rc<Player>,
    pub presenter: &'a SharedPresenter,
    /// 時鐘的毫秒（和 Presenter 同一個）
    pub now: N,
    /// 原檔：（內容, 副檔名, 存檔用的檔名）
    pub source: Rc<(Vec<u8>, String, String)>,
    /// 照文件重算顯示時間軸（回到顯示時用）
    pub rebuild: Box<dyn Fn(&karastella_core::ir::Document) -> Display>,
    /// 設定（記著的校正量）與設定檔（校正量存回它所在的資料夾）
    pub calib_layer: Option<karastella_core::settings::Layer>,
    pub calib_config: Option<String>,
    /// 歌的長度（毫秒）
    pub end_ms: u32,
}

/// 接好之後，示範的按鍵、每一格的更新、模擬操作還要用的東西（計時器也在這裡，跟著它活著）。
pub(crate) struct Wiring {
    pub tap_on: Rc<Cell<bool>>,
    pub tapper: Rc<RefCell<Option<crate::tapping::Tapper>>>,
    pub calib_ns: Rc<Cell<i64>>,
    pub looping: Rc<Cell<Option<(karastella_core::ir::Id, i64)>>>,
    pub wrapped_at: Rc<Cell<Option<f64>>>,
    pub do_stamp: Rc<dyn Fn()>,
    pub toggle_play: Rc<dyn Fn()>,
    pub enter_tap: Rc<dyn Fn()>,
    pub leave_tap: Rc<dyn Fn()>,
    pub save_tap: Rc<dyn Fn()>,
    pub tap_do: TapDo,
    pub toggle_loop: Rc<dyn Fn()>,
    pub set_speed: Rc<dyn Fn(i32)>,
    _timers: (slint::Timer, Rc<slint::Timer>, slint::Timer, slint::Timer),
    /// 新版的播放器畫面（player_ui；功能 app-next）
    #[cfg(feature = "app-next")]
    _player: slint::Timer,
}

thread_local! {
    /// 打點畫面開著（[`is_open`]）
    static OPEN: Cell<bool> = const { Cell::new(false) };
    /// 這一輪打過點（[`was_edited`]）
    static EDITED: Cell<bool> = const { Cell::new(false) };
}

/// 打點畫面開著嗎：開著時不重建畫面（外掛編好了要重新載入歌詞時等它關掉）。
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn is_open() -> bool {
    OPEN.with(Cell::get)
}

/// 這一輪打過點嗎：打過的話，畫面上是打過的時間，不重新載入原檔。
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn was_edited() -> bool {
    EDITED.with(Cell::get)
}

impl Wiring {
    /// 這一輪要結束了（換歌、重建畫面）：打到一半的先自動存一份。
    pub(crate) fn save_progress(&self) {
        if let (Some(t), Ok(d)) = (self.tapper.borrow_mut().as_mut(), write_dir())
            && let Err(e) = t.autosave(&d)
        {
            crate::say!("自動存檔失敗：{e}");
        }
    }
}

/// 打點面板的 `unit(行, 單位)` 回呼裡，單位＝這個值表示「這一行重來」（ui/tapping.slint 的快速打點控制列）。
const RESTART_LINE: i32 = -2;

/// 把打點面板的回呼接起來。
pub(crate) fn wire<N: Fn() -> f64 + Copy + 'static>(ctx: Context<'_, N>) -> Wiring {
    let Context {
        ui,
        player,
        presenter,
        now,
        source: tap_source,
        rebuild,
        calib_layer,
        calib_config,
        end_ms,
    } = ctx;
    // 打點畫面：狀態與動作
    // 一般是開了就播；從編輯器回來重建、原本停著時是暫停（不然按鈕寫「暫停」、第一次按播放沒有作用）
    #[cfg(target_os = "android")]
    let playing = Rc::new(Cell::new(!crate::android::continues_paused()));
    #[cfg(not(target_os = "android"))]
    let playing = Rc::new(Cell::new(true));
    let tap_on = Rc::new(Cell::new(false));
    OPEN.with(|o| o.set(false));
    EDITED.with(|x| x.set(false));
    let tapper: Rc<RefCell<Option<crate::tapping::Tapper>>> = Rc::default();
    // 停止後的寬限期限（tap-flow §2.4：校正量的絕對值＋300 ms）
    let live_until: Rc<Cell<Option<u64>>> = Rc::default();
    const GRACE_NS: u64 = 300_000_000;
    // 延遲校正（tap-flow §4；照輸出裝置存進設定，暫定 PV-152）：校正量（奈秒，通常為負）與校正中的狀態
    let calib_ns: Rc<Cell<i64>> = Rc::new(Cell::new(0));
    // 播放速度（打點畫面；tap-flow §2.2：蓋章的值不受速度影響；暫定 PV-154）。顯示端的對時假設原速，所以只在打點畫面用
    let speed: Rc<Cell<f64>> = Rc::new(Cell::new(1.0));
    let calib: Rc<RefCell<Option<crate::calibration::Calibrating>>> = Rc::default();
    // 校正量存在哪個設定資料夾：有設定檔就是它所在的資料夾；Android 沒有設定檔時是 App 的資料夾
    let calib_dir: Option<std::path::PathBuf> = calib_config
        .as_deref()
        .and_then(|c| {
            std::path::Path::new(c)
                .parent()
                .map(std::path::Path::to_path_buf)
        })
        .or_else(|| {
            if cfg!(target_os = "android") {
                std::env::current_dir().ok()
            } else {
                None
            }
        });
    // 這個輸出裝置記著的校正量（audio.calibration；和 Studio 同一個鍵）。進打點畫面時再看一次：
    // 換了耳機或喇叭就改用那個裝置記著的（PV-155）
    let calib_device: Rc<RefCell<Option<String>>> = Rc::default();
    let refresh_calib: Rc<dyn Fn() -> Option<String>> = {
        let (dev, cn, dir, layer) = (
            calib_device.clone(),
            calib_ns.clone(),
            calib_dir.clone(),
            calib_layer.clone(),
        );
        Rc::new(move || {
            let now = default_device_id();
            if *dev.borrow() == now && now.is_some() {
                return None;
            }
            *dev.borrow_mut() = now.clone();
            let name = now?;
            // 設定檔可能這次執行裡剛存過：有設定資料夾就重新讀
            let fresh = dir.as_deref().and_then(|d| {
                karastella_core::sandbox::ConfigDir::open(d, false)
                    .ok()
                    .map(|cd| karastella_core::settings::store::load(&cd).layer)
            });
            let ms = stored_calibration(fresh.as_ref().or(layer.as_ref()), &name);
            cn.set(ms.map_or(0, |m| (m * 1e6).round() as i64));
            crate::say!("校正：輸出裝置 {name}、校正量 {ms:?} ms");
            Some(match ms {
                Some(m) => ttf(
                    "輸出裝置：{0}（使用已記住的校正值 {1} ms）",
                    &[&name, &format!("{m:+.0}").replace('-', "−")],
                ),
                None => ttf("輸出裝置：{0}（尚未校正）", &[&name]),
            })
        })
    };
    refresh_calib();
    // 蓋章：第一個動作就問時鐘這一下聽到的位置（tech-stack §2），畫面更新排在後面
    let do_stamp: Rc<dyn Fn()> = {
        let (pl, tp, lu, w, cn, ca) = (
            player.clone(),
            tapper.clone(),
            live_until.clone(),
            ui.as_weak(),
            calib_ns.clone(),
            calib.clone(),
        );
        Rc::new(move || {
            // 校正中：記下這一下聽到的滴答聲軌位置（不扣校正）
            if let Some(c) = ca.borrow_mut().as_mut() {
                c.tap();
                return;
            }
            let heard = pl.clock().tap_heard(pl.now_ns(), cn.get(), lu.get(), false);
            let mut g = tp.borrow_mut();
            let Some(t) = g.as_mut() else {
                return;
            };
            let msg = match heard.frame {
                Some(f) => t.stamp(pl.clock().frame_to_ms(f).round() as i64, heard.live),
                None => tt("尚未開始播放，此次未蓋章"),
            };
            crate::say!("打點：{msg}");
            if let Some(u) = w.upgrade() {
                tap_refresh(&u, t, Some(msg));
            }
        })
    };
    // 播放／暫停（鍵盤、打點畫面的按鈕共用）
    let toggle_play: Rc<dyn Fn()> = {
        let (pl, pr, pg, lu, w, cn) = (
            player.clone(),
            presenter.clone(),
            playing.clone(),
            live_until.clone(),
            ui.as_weak(),
            calib_ns.clone(),
        );
        Rc::new(move || {
            let t = now();
            let on = !pg.get();
            pg.set(on);
            pl.send(if on { Command::Play } else { Command::Pause });
            lu.set((!on).then(|| pl.now_ns() + GRACE_NS + cn.get().unsigned_abs()));
            let mut p = pr.borrow_mut();
            let s = p
                .follower
                .set_state(if on { State::Play } else { State::Pause }, t);
            p.apply(s);
            if let Some(u) = w.upgrade() {
                u.set_tap_playing(on);
            }
            crate::say!("{}", if on { "繼續" } else { "暫停" });
        })
    };
    // 進入打點畫面（第一次才開工作階段）
    let enter_tap: Rc<dyn Fn()> = {
        let (tp, src, on, w, pg) = (
            tapper.clone(),
            tap_source.clone(),
            tap_on.clone(),
            ui.as_weak(),
            playing.clone(),
        );
        let rc = refresh_calib.clone();
        Rc::new(move || {
            let Some(u) = w.upgrade() else {
                return;
            };
            let mut g = tp.borrow_mut();
            // 接著開的自動存檔叫什麼
            let mut restored: Option<String> = None;
            if g.is_none() {
                match crate::tapping::Tapper::open(src.0.clone(), &src.1, &src.2) {
                    Ok(t) => {
                        // 這首有自動存的進度（和原檔不同）就接著它開（PV-153）
                        let auto = write_dir()
                            .ok()
                            .and_then(|d| t.read_autosave(&d))
                            .filter(|(_, b)| *b != src.0);
                        let resumed = auto.and_then(|(file, b)| {
                            let t = crate::tapping::Tapper::open(b, &src.1, &src.2).ok()?;
                            Some((file, t))
                        });
                        *g = Some(match resumed {
                            Some((file, t)) => {
                                restored = Some(file);
                                t
                            }
                            None => t,
                        });
                    }
                    Err(e) => {
                        crate::say!("打點畫面開不了：{e}");
                        // 這首沒有歌詞：說找不到歌詞，不說格式認不得
                        #[cfg(target_os = "android")]
                        crate::intent::toast(&if src.0.is_empty() {
                            tt("找不到此曲的歌詞")
                        } else {
                            e
                        });
                        return;
                    }
                }
            }
            if let Some(t) = g.as_ref() {
                u.set_tap_title(src.2.clone().into());
                u.set_tap_playing(pg.get());
                tap_refresh(&u, t, None);
                if let Some(file) = &restored {
                    u.set_tap_restored(true);
                    let m = ttf(
                        "接著上次自動存的進度（{0}）；要從原檔重新開始，按「重來」",
                        &[&format!("autosave/{file}")],
                    );
                    crate::say!("打點：{m}");
                    u.set_tap_status(m.into());
                }
            }
            on.set(true);
            OPEN.with(|o| o.set(true));
            u.set_tap_mode(true);
            // 輸出裝置換了：改用那個裝置記著的校正量，狀態列說一聲
            if let Some(m) = rc() {
                u.set_tap_status(m.into());
            }
            crate::say!("進入打點畫面");
        })
    };
    // 回到顯示：照打過的時間重算顯示
    let leave_tap: Rc<dyn Fn()> = {
        let (tp, on, w, pr) = (
            tapper.clone(),
            tap_on.clone(),
            ui.as_weak(),
            presenter.clone(),
        );
        let (sp, spl) = (speed.clone(), player.clone());
        Rc::new(move || {
            on.set(false);
            OPEN.with(|o| o.set(false));
            if let Some(u) = w.upgrade() {
                u.set_tap_mode(false);
            }
            // 回到原速
            if sp.get() != 1.0 {
                sp.set(1.0);
                spl.send(Command::Rate(1.0));
                if let Some(u) = w.upgrade() {
                    u.set_tap_speed("1.0×".into());
                }
            }
            // 離開時也自動存一次（PV-153）
            if let (Some(t), Ok(d)) = (tp.borrow_mut().as_mut(), write_dir())
                && let Err(e) = t.autosave(&d)
            {
                crate::say!("自動存檔失敗：{e}");
            }
            if let Some(t) = tp.borrow().as_ref() {
                EDITED.with(|x| x.set(t.edited()));
                let mut p = pr.borrow_mut();
                p.set_display(Some(LyricsTimeline(rebuild(t.document()))));
                p.refresh();
            }
            crate::say!("回到顯示（照打過的時間）");
        })
    };
    let save_tap: Rc<dyn Fn()> = {
        let (tp, w) = (tapper.clone(), ui.as_weak());
        Rc::new(move || {
            let mut g = tp.borrow_mut();
            let Some(t) = g.as_mut() else {
                return;
            };
            let msg = match write_dir()
                .map_err(|e| e.to_string())
                .and_then(|d| t.save(&d))
            {
                Ok(p) => {
                    #[cfg(all(target_os = "android", feature = "app-next"))]
                    remember_saved(&p);
                    ttf("已儲存：{0}", &[&p.display().to_string()]) + &t.lost()
                }
                Err(e) => e,
            };
            crate::say!("存檔：{msg}");
            if let Some(u) = w.upgrade() {
                u.set_tap_status(msg.into());
            }
        })
    };
    // 打點畫面的其他動作：交給核心、再更新畫面
    let tap_do: TapDo = {
        let (tp, w) = (tapper.clone(), ui.as_weak());
        Rc::new(move |f| {
            let mut g = tp.borrow_mut();
            let Some(t) = g.as_mut() else {
                return;
            };
            let msg = f(t);
            crate::say!("打點畫面：{msg}");
            if let Some(u) = w.upgrade() {
                tap_refresh(&u, t, Some(msg));
            }
        })
    };
    // 換速度：`dir` 0＝照按鈕輪替（1.0 → 0.75 → 0.5 → 1.0），−1／+1＝放慢／加快一檔（0.5、0.75、1.0、1.25、1.5）
    let set_speed: Rc<dyn Fn(i32)> = {
        let (sp, pl, w) = (speed.clone(), player.clone(), ui.as_weak());
        Rc::new(move |dir| {
            const STEPS: [f64; 5] = [0.5, 0.75, 1.0, 1.25, 1.5];
            let cur = sp.get();
            let i = STEPS
                .iter()
                .position(|x| (*x - cur).abs() < 1e-6)
                .unwrap_or(2);
            let next = match dir {
                0 => match i {
                    2 => 0.75,
                    1 => 0.5,
                    _ => 1.0,
                },
                d if d < 0 => STEPS[i.saturating_sub(1)],
                _ => STEPS[(i + 1).min(STEPS.len() - 1)],
            };
            sp.set(next);
            pl.send(Command::Rate(next));
            let label = format!("{next}×").replace("1×", "1.0×");
            let m = ttf("速度 {0}（蓋章時間依歌曲原本的時間）", &[&label]);
            crate::say!("速度：{m}");
            if let Some(u) = w.upgrade() {
                u.set_tap_speed(label.into());
                u.set_tap_status(m.into());
            }
        })
    };
    {
        let f = set_speed.clone();
        ui.on_tap_cycle_speed(move || f(0));
    }
    // 自動存（PV-153）：有改動時每 5 秒寫一份到 autosave/（不在按下的那一刻寫，不拖慢蓋章）
    let autosave_timer = slint::Timer::default();
    {
        let (tp, w) = (tapper.clone(), ui.as_weak());
        autosave_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_secs(5),
            move || {
                let Ok(d) = write_dir() else {
                    return;
                };
                let mut g = tp.borrow_mut();
                let Some(t) = g.as_mut() else {
                    return;
                };
                match t.autosave(&d) {
                    Ok(Some(p)) => crate::say!("自動存：{}", p.display()),
                    Ok(None) => {}
                    Err(e) => {
                        crate::say!("自動存檔失敗：{e}");
                        if let Some(u) = w.upgrade() {
                            u.set_tap_status(ttf("自動存檔失敗：{0}", &[&e]).into());
                        }
                    }
                }
            },
        );
    }
    // 重來：刪掉自動存的進度、從原檔重新開
    {
        let (tp, src, w) = (tapper.clone(), tap_source.clone(), ui.as_weak());
        ui.on_tap_start_over(move || {
            let Some(u) = w.upgrade() else {
                return;
            };
            match crate::tapping::Tapper::open(src.0.clone(), &src.1, &src.2) {
                Ok(t) => {
                    let gone = write_dir()
                        .map_err(|e| e.to_string())
                        .and_then(|d| t.drop_autosave(&d).map_err(|e| e.to_string()));
                    let said = match gone {
                        Ok(_) => tt("已從原檔重新開始（已刪除自動儲存的進度）"),
                        Err(e) => {
                            crate::say!("自動存的進度刪不掉：{e}");
                            tt("已從原檔重新開始，但無法刪除自動儲存的進度。")
                        }
                    };
                    crate::say!("打點：從原檔重來");
                    tap_refresh(&u, &t, Some(said));
                    *tp.borrow_mut() = Some(t);
                    u.set_tap_restored(false);
                }
                Err(e) => crate::say!("原檔開不了：{e}"),
            }
        });
    }
    // 循環目前行（tap-flow §2.4）：A＝行頭往前預捲 2 秒（tap.preroll_s 的預設）、B＝行尾（沒有就下一行開始、曲尾）＋寬限；
    // 播到 B 繞回 A；繞回之後過了寬限時間、游標還在那一行就回到第一站（PV-2）。（行 id, 有效開始, 繞回的時刻〔牆鐘毫秒〕）
    let looping: Rc<Cell<Option<(karastella_core::ir::Id, i64)>>> = Rc::default();
    let wrapped_at: Rc<Cell<Option<f64>>> = Rc::default();
    let toggle_loop: Rc<dyn Fn()> = {
        let (pl, tp, lp, w, cn, pg, tg) = (
            player.clone(),
            tapper.clone(),
            looping.clone(),
            ui.as_weak(),
            calib_ns.clone(),
            playing.clone(),
            toggle_play.clone(),
        );
        Rc::new(move || {
            let say = |m: String| {
                crate::say!("循環：{m}");
                if let Some(u) = w.upgrade() {
                    u.set_tap_status(m.into());
                }
            };
            if lp.get().is_some() {
                lp.set(None);
                pl.send(Command::Loop(None));
                if let Some(u) = w.upgrade() {
                    u.set_tap_looping(false);
                }
                return say(tt("已關閉循環"));
            }
            let span = match tp.borrow().as_ref() {
                Some(t) => t.loop_span(Some(i64::from(end_ms))),
                None => return,
            };
            let (line, start, end, n) = match span {
                Ok(s) => s,
                Err(e) => return say(e),
            };
            let grace = 300 + cn.get().unsigned_abs() / 1_000_000;
            let a = (start - 2_000).max(0);
            let b = (end.unwrap_or(i64::from(end_ms)) + grace as i64).min(i64::from(end_ms));
            let fr = |ms: i64| (ms as f64 * f64::from(pl.sample_rate()) / 1000.0) as u64;
            pl.send(Command::Loop(Some((fr(a), fr(b)))));
            pl.send(Command::Seek(fr(a)));
            lp.set(Some((line, start)));
            if let Some(u) = w.upgrade() {
                u.set_tap_looping(true);
            }
            if !pg.get() {
                tg();
            }
            say(ttf(
                "循環第 {0} 行（{1}～{2}，再按一次即關閉）",
                &[
                    &n.to_string(),
                    &crate::tapping::time_text(a),
                    &crate::tapping::time_text(b),
                ],
            ));
        })
    };
    // 延遲校正：先停歌、開一條滴答聲的輸出流（先空轉 1 秒，和播歌一樣），跟著拍子按打點區或 F／J
    let calib_timer = Rc::new(slint::Timer::default());
    {
        let (ca, cn, w, pg, tg, ct) = (
            calib.clone(),
            calib_ns.clone(),
            ui.as_weak(),
            playing.clone(),
            toggle_play.clone(),
            calib_timer.clone(),
        );
        let (dv, dd) = (calib_device.clone(), calib_dir.clone());
        ui.on_tap_calibrate(move || {
            if ca.borrow().is_some() {
                return;
            }
            if pg.get() {
                tg();
            }
            let set = |m: String| {
                crate::say!("校正：{m}");
                if let Some(u) = w.upgrade() {
                    u.set_tap_status(m.into());
                }
            };
            let c = match crate::calibration::Calibrating::start() {
                Ok(c) => c,
                Err(e) => return set(ttf("無法開啟輸出裝置：{0}", &[&e])),
            };
            *ca.borrow_mut() = Some(c);
            if let Some(u) = w.upgrade() {
                u.set_tap_calibrating(true);
            }
            set(ttf(
                "延遲校正：滴答聲每 {0} 秒一次，先播放 {1} 次預備拍，再播放 {2} 次；請跟著節拍按下方的打點區（也可使用 F／J）",
                &[
                    &format!("{:.1}", f64::from(crate::calibration::INTERVAL_MS) / 1000.0),
                    &crate::calibration::COUNT_IN.to_string(),
                    &crate::calibration::COUNT.to_string(),
                ],
            ));
            let (ca2, cn2, w2, ct2) = (ca.clone(), cn.clone(), w.clone(), ct.clone());
            let (dev2, dir2) = (dv.clone(), dd.clone());
            ct.start(
                slint::TimerMode::Repeated,
                Duration::from_millis(100),
                move || {
                    let mut g = ca2.borrow_mut();
                    let Some(c) = g.as_mut() else {
                        ct2.stop();
                        return;
                    };
                    let p = c.poll();
                    let o = match p {
                        crate::calibration::Progress::Warming => return,
                        crate::calibration::Progress::Done(o) => o,
                        _ => {
                            let text = crate::calibration::progress_text("TapTablet", &p);
                            if let Some(u) = w2.upgrade() {
                                u.set_tap_status(ttf("延遲校正：{0}（跟著拍子按）", &[&text]).into());
                            }
                            return;
                        }
                    };
                    // 放完：核心判定好了
                    let c = g.take().expect("上面看過有");
                    drop(g);
                    ct2.stop();
                    let mut msg = crate::calibration::result_text(&o);
                    if o.can_apply() {
                        cn2.set((o.offset_ms * 1e6).round() as i64);
                        let dev_now = dev2.borrow().clone();
                        match (&dev_now, &dir2) {
                            (Some(dev), Some(dir)) => match save_calibration(dir, dev, &o) {
                                Ok(()) => {
                                    msg.push('\n');
                                    msg.push_str(&tt("已記住（這個輸出裝置）"));
                                }
                                Err(e) => {
                                    msg.push('\n');
                                    msg.push_str(&ttf("無法儲存（{0}），僅套用於本次", &[&e]));
                                }
                            },
                            (None, _) => {
                                msg.push('\n');
                                msg.push_str(&tt("僅套用於本次（無法識別輸出裝置）"));
                            }
                            (_, None) => {
                                msg.push('\n');
                                msg.push_str(&tt("僅套用於本次（沒有設定資料夾）"));
                            }
                        }
                    }
                    crate::say!("校正：{msg}（按了 {} 下）", c.taps());
                    if let Some(u) = w2.upgrade() {
                        u.set_tap_calibrating(false);
                        u.set_tap_status(msg.into());
                    }
                },
            );
        });
    }
    {
        let (tp, w) = (tapper.clone(), ui.as_weak());
        ui.on_tap_relayout(move || {
            if let (Some(u), Some(t)) = (w.upgrade(), tp.borrow().as_ref()) {
                tap_lines(&u, t);
            }
        });
        let f = toggle_loop.clone();
        ui.on_tap_toggle_loop(move || f());
        let f = do_stamp.clone();
        ui.on_tap_press(move || f());
        let f = toggle_play.clone();
        ui.on_tap_play(move || f());
        let f = leave_tap.clone();
        ui.on_tap_back(move || f());
        let f = enter_tap.clone();
        ui.on_open_tap(move || f());
        let f = save_tap.clone();
        ui.on_tap_save(move || f());
        let f = tap_do.clone();
        ui.on_tap_undo(move || f(&|t| t.undo()));
        let f = tap_do.clone();
        ui.on_tap_redo(move || f(&|t| t.redo()));
        let f = tap_do.clone();
        ui.on_tap_set_target(move |k| f(&|t| t.set_target(usize::try_from(k).unwrap_or(1))));
        let f = tap_do.clone();
        ui.on_tap_unit(move |l, k| {
            // 快速打點的「這一行重來」走同一個回呼（單位 −2；不另加 LyricsView 的回呼）
            if k == RESTART_LINE {
                if let Ok(l) = usize::try_from(l) {
                    f(&|t| t.restart_line(l));
                }
                return;
            }
            // 快速打點的「上一行」在第一行時會送 −1：不動（不是跳到第一行）
            let (Ok(l), Ok(k)) = (usize::try_from(l), usize::try_from(k)) else {
                return;
            };
            f(&|t| t.click(l, k));
        });
        let w = ui.as_weak();
        ui.on_tap_seek(move |forward| {
            if let Some(u) = w.upgrade() {
                u.invoke_key(if forward { "." } else { "," }.into(), false, false);
            }
        });
        #[cfg(target_os = "android")]
        {
            // 分享出去（暫定 PV-151）：打好的歌詞以文字交給系統的分享選單
            ui.set_tap_can_share(true);
            let (tp, w) = (tapper.clone(), ui.as_weak());
            ui.on_tap_share(move || {
                let g = tp.borrow();
                let Some(t) = g.as_ref() else {
                    return;
                };
                let msg = match t
                    .export_text()
                    .and_then(|(name, text)| crate::intent::share_text(&name, &text))
                {
                    Ok(()) => tt("已開啟分享選單"),
                    Err(e) => ttf("無法分享：{0}", &[&e]),
                };
                crate::say!("分享：{msg}");
                if let Some(u) = w.upgrade() {
                    u.set_tap_status(msg.into());
                }
            });
            ui.set_show_buttons(true);
            // 平板的設定頁：寫設定檔所在的資料夾（Android 是 App 的資料夾），示範程式每秒看設定檔、即時套用
            if let Some(d) = calib_dir.clone() {
                crate::tablet_settings::wire(ui, d);
            }
            // 開檔：「所有檔案存取權」開著時開音樂資料夾的選歌清單（PV-322），不然叫出系統的選檔畫面
            let pick_dir = calib_dir.clone();
            ui.on_open_picker(move || {
                if pick_dir
                    .as_deref()
                    .is_some_and(crate::tablet_settings::music_list_ready)
                {
                    crate::tablet_settings::request_music_list();
                    crate::say!("叫出選歌清單");
                } else if crate::intent::pick() {
                    crate::say!("叫出選檔畫面");
                }
            });
        }
    }

    // 播到曲尾：播放器自己停在結尾（karastella-audio），這邊「播放中」的旗標、跟隨器、按鈕也跟著翻成停
    // （Android 平板冒煙：原本旗標一直是「播放中」，按鈕寫「暫停」、要按兩下才重新播）。
    // 停在曲尾時再按播放，播放器從頭播。剛按過播放／暫停的 0.5 秒內不翻：指令還沒被播放器處理時位置仍在曲尾。
    let end_timer = slint::Timer::default();
    {
        let (pl, pr, pg, lu, w, cn) = (
            player.clone(),
            presenter.clone(),
            playing.clone(),
            live_until.clone(),
            ui.as_weak(),
            calib_ns.clone(),
        );
        let (since, last) = (Cell::new(0.0f64), Cell::new(true));
        // 打點中播完不換歌（新版的播放清單只在看歌詞時接下一首）
        #[cfg(feature = "app-next")]
        let tap_on_end = tap_on.clone();
        end_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(100),
            move || {
                let t = now();
                // 輸出流被外部停掉（耳機拔掉、藍牙斷線、系統中斷；karastella-audio 記下原因）：播放器已經停了，
                // 這邊也翻成停（之前沒人讀，畫面以為還在播）。接著改用系統現在的預設輸出裝置
                // 重開、停在聲音停下的地方（和 Studio 一樣；tap-flow §1.2）；重開不了才說「已停止」
                if let Some(reason) = pl.events().take_stopped() {
                    pg.set(false);
                    last.set(false);
                    since.set(t);
                    let mut p = pr.borrow_mut();
                    let s = p.follower.set_state(State::Pause, t);
                    p.apply(s);
                    let reopened = pl.reopen_default();
                    if let Some(u) = w.upgrade() {
                        u.set_tap_playing(false);
                        u.set_tap_status(
                            tt(if reopened.is_ok() {
                                "輸出裝置已變更，已於目前位置暫停"
                            } else {
                                "輸出裝置已中斷，播放已停止"
                            })
                            .into(),
                        );
                    }
                    match reopened {
                        Ok(()) => crate::say!(
                            "輸出流停了（{reason:?}）：改用{}重開，停在 {:.0} ms",
                            pl.current_device_name(),
                            pl.position()
                                .map_or(0.0, |p| pl.clock().frame_to_ms(p.frame))
                        ),
                        Err(e) => crate::say!("輸出流停了（{reason:?}），重開不了：{e}"),
                    }
                    return;
                }
                if pg.get() != last.get() {
                    last.set(pg.get());
                    since.set(t);
                }
                if !pg.get() || t - since.get() < 500.0 {
                    return;
                }
                let Some(pos) = pl.position() else {
                    return;
                };
                if pos.playing || pl.clock().frame_to_ms(pos.frame) < f64::from(end_ms) - 50.0 {
                    return;
                }
                pg.set(false);
                last.set(false);
                lu.set(Some(pl.now_ns() + GRACE_NS + cn.get().unsigned_abs()));
                let mut p = pr.borrow_mut();
                let s = p.follower.set_state(State::Pause, t);
                p.apply(s);
                if let Some(u) = w.upgrade() {
                    u.set_tap_playing(false);
                }
                crate::say!("播完：停在結尾（再按播放從頭播）");
                // 新版：照播放清單與重播換下一首（player.md §1.3）
                #[cfg(feature = "app-next")]
                if !tap_on_end.get() && crate::player_ui::finished() {
                    crate::say!("播放器：接著播下一首");
                }
            },
        );
    }

    // App 切到背景（別的 App、桌面、關螢幕）：打點中若在播就暫停（背景打不了點，歌繼續走會漏打）；回來時停著、
    // 點一下繼續。一般播放照樣在背景播（和一般音樂 App 一樣，
    // 離開 App 也繼續播；PV-301）。自己叫出的選檔畫面蓋著時不算。
    let life_timer = slint::Timer::default();
    #[cfg(target_os = "android")]
    {
        let (pg, tg, w) = (playing.clone(), toggle_play.clone(), ui.as_weak());
        let tapping = tap_on.clone();
        let shown = Cell::new(true);
        let hidden_sent: Cell<Option<bool>> = Cell::new(None);
        life_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(250),
            move || {
                let Some(v) = crate::intent::visible() else {
                    return;
                };
                crate::android::VISIBLE.store(v, std::sync::atomic::Ordering::Relaxed);
                // 浮動歌詞：App 正顯示自己的歌詞時藏起來、離開就出現（PV-476；變了才送）
                if let Some(u) = w.upgrade() {
                    // 設定畫面：新版是 SettingsHost（嵌在主畫面裡）、陽春版是 settings-mode
                    let lyrics_screen = !u.get_settings_mode()
                        && !u.global::<crate::SettingsHost>().get_shown()
                        && !crate::window_stack::stacked()
                        && (u.get_tap_mode() || u.global::<crate::Player>().get_on());
                    let hide = crate::android::overlay_should_hide(v, lyrics_screen);
                    if hidden_sent.get() != Some(hide) {
                        hidden_sent.set(Some(hide));
                        let _ = crate::intent::overlay_hidden(hide);
                    }
                }
                if v == shown.get() {
                    return;
                }
                shown.set(v);
                if v {
                    crate::say!("回到前景");
                    // 剛從系統設定授權回來
                    if let Ok(d) = std::env::current_dir() {
                        crate::android::rename_shared_lyrics(&d);
                    }
                } else if !tapping.get() {
                    crate::say!("切到背景（繼續播）");
                } else if pg.get() {
                    tg();
                    if let Some(u) = w.upgrade() {
                        u.set_tap_status(tt("切到背景，已暫停").into());
                    }
                    crate::say!("切到背景（打點中）：已暫停");
                } else {
                    crate::say!("切到背景");
                }
            },
        );
    }

    // 新版：播放器畫面（ui/player.slint；player.md）疊在歌詞上
    #[cfg(feature = "app-next")]
    let player_timer = crate::player_ui::attach(
        ui,
        crate::player_ui::Ctx {
            player: player.clone(),
            end_ms,
            toggle_play: toggle_play.clone(),
            enter_tap: enter_tap.clone(),
            set_speed: set_speed.clone(),
            audio: crate::player_ui::current_audio(),
            config_dir: calib_config.as_deref().and_then(|c| {
                std::path::Path::new(c)
                    .parent()
                    .map(std::path::Path::to_path_buf)
            }),
        },
    );

    Wiring {
        tap_on,
        tapper,
        calib_ns,
        looping,
        wrapped_at,
        do_stamp,
        toggle_play,
        enter_tap,
        leave_tap,
        save_tap,
        tap_do,
        toggle_loop,
        set_speed,
        _timers: (autosave_timer, calib_timer, end_timer, life_timer),
        #[cfg(feature = "app-next")]
        _player: player_timer,
    }
}

use crate::studio_audio::{default_device_id, stored_calibration};

/// 存好的這一份記成這首歌用的歌詞（同「改選歌詞…」）：同名的別首歌存成「01 (2).lrc」時，照檔名找不到它。
/// 只開歌詞檔、沒有音檔時沒有東西可記。
#[cfg(all(target_os = "android", feature = "app-next"))]
fn remember_saved(file: &std::path::Path) {
    let (Some(audio), Ok(dir)) = (crate::android::audio(), std::env::current_dir()) else {
        return;
    };
    let song = karastella_core::discovery::Song {
        path: Some(audio),
        ..karastella_core::discovery::Song::default()
    };
    let chosen = crate::song::Chosen {
        layer: karastella_core::discovery::Layer::Workdir.name().into(),
        path: Some(file.to_path_buf()),
    };
    let done = karastella_core::sandbox::ConfigDir::open(&dir, false)
        .map_err(|e| format!("{e:?}"))
        .and_then(|cd| crate::songlyrics::remember_lyrics(&cd, &song, &chosen));
    if let Err(e) = done {
        crate::say!("存檔：記不住這首用哪一份歌詞（{e}）");
    }
    // 「編輯」、同步程度、歌詞來源換成剛存的這一份
    crate::player_ui::lyrics_saved(file);
}

/// 翻一句（打點畫面；情境 TapTablet，`src/tr_extra.rs`）。
fn tt(src: &str) -> String {
    crate::tc("TapTablet", "", src)
}

/// 翻一句再填參數。
fn ttf(src: &str, args: &[&str]) -> String {
    crate::tf("TapTablet", src, args)
}

/// 打點畫面的一個動作：交給核心（回傳狀態列的說明），再更新畫面。
pub(crate) type TapDo = Rc<dyn Fn(&dyn Fn(&mut crate::tapping::Tapper) -> String)>;

/// 打點畫面的資料（清單、游標、對象、狀態列）照工作階段更新。`msg`：剛做的動作的說明（加在下一站的說明前面）。
pub(crate) fn tap_refresh(ui: &LyricsView, t: &crate::tapping::Tapper, msg: Option<String>) {
    tap_lines(ui, t);
    let hint = t.hint();
    let text = match msg {
        // 剛做的就是移到這一站（或已到最後）：同一句不寫兩次
        Some(m) if !m.is_empty() && m != hint => ttf("{0}\n下一站：{1}", &[&m, &hint]),
        _ => hint,
    };
    // 手機橫放只留一行的高度
    let high = ui.window().size().height as f32 / ui.window().scale_factor().max(0.1);
    ui.set_tap_status(if short(high) {
        text.replace('\n', "　").into()
    } else {
        text.into()
    });
}

/// 手機橫放（畫面高 `h`，邏輯像素）：打點畫面的按鈕、說明與打點區都縮小（ui/tapping.slint 的 `short`，同一個門檻）。
fn short(h: f32) -> bool {
    h > 0.0 && h < 500.0
}

/// 快速打點的歌詞帶：畫面寬 `w`、高 `h`（邏輯像素）。回（各列, 框與字級, 游標在第幾列〔整首打完時沒有〕）。
pub(crate) fn band_data(
    lines: Vec<crate::tapping::LineView>,
    w: f32,
    h: f32,
) -> (Vec<crate::TLine>, crate::TBand, Option<usize>) {
    use crate::tapping::{band, band_margin, band_scale, band_small};
    // 手機橫放：字小一點，看得到目前這一行和下一行
    let s = band_scale(w, h) * if short(h) { 0.8 } else { 1.0 };
    let b = band(lines, w, s);
    let frame = crate::TBand {
        scale: s,
        margin: band_margin(w),
        small: band_small(s),
        y: b.frame.0,
        h: b.frame.1,
        cursor_y: b.cursor.0,
        cursor_h: b.cursor.1,
        total: b.height,
    };
    let rows = b.rows.into_iter().map(|r| tap_line(r, true)).collect();
    (rows, frame, b.cursor_row)
}

/// 一列的畫面資料。`modern`：快速打點的歌詞帶。
fn tap_line(r: crate::tapping::BandRow, modern: bool) -> crate::TLine {
    use crate::tapping::{BandRow, Kind, unit_time};
    use slint::{ModelRc, VecModel};
    let BandRow { row: l, kind, y, h } = r;
    crate::TLine {
        look: match kind {
            Kind::Current => 1,
            Kind::Next => 2,
            Kind::Before => 3,
            Kind::After => 4,
        },
        text: if kind == Kind::Current {
            slint::SharedString::new()
        } else {
            l.units
                .iter()
                .map(|u| u.text.as_str())
                .collect::<String>()
                .into()
        },
        time: l
            .start
            .filter(|_| l.last_row && kind != Kind::Current)
            .map(|ms| unit_time(ms).into())
            .unwrap_or_default(),
        y,
        h,
        line: i32::try_from(l.line).unwrap_or(0),
        first: i32::try_from(l.first).unwrap_or(0),
        first_row: l.first_row,
        last_row: l.last_row,
        no: i32::try_from(l.no).unwrap_or(i32::MAX),
        // 目前這一行以外只寫整列的字：不帶單位，沒變的列才認得出來
        units: if modern && kind != Kind::Current {
            ModelRc::default()
        } else {
            ModelRc::new(VecModel::from(
                l.units
                    .into_iter()
                    .map(|u| crate::TUnit {
                        time: u.time.map_or_else(|| "—".to_string(), unit_time).into(),
                        text: u.text.into(),
                        timed: u.timed,
                        cursor: u.cursor,
                        ruby: ModelRc::new(VecModel::from(
                            u.ruby
                                .into_iter()
                                .map(|s| crate::TSeg {
                                    text: s.text.into(),
                                    timed: s.timed,
                                    cursor: s.cursor,
                                })
                                .collect::<Vec<_>>(),
                        )),
                    })
                    .collect::<Vec<_>>(),
            ))
        },
        head_cursor: l.head_cursor,
        end_cursor: l.end_cursor,
        end_timed: l.end_timed,
        current: l.current,
    }
}

/// 每打一下只換有變的列（整首重建的話，長的歌每一下都要重做上百列）；列數不同時回新的清單，由呼叫端換上。
pub(crate) fn update_lines(
    old: &slint::ModelRc<crate::TLine>,
    rows: Vec<crate::TLine>,
) -> Option<slint::ModelRc<crate::TLine>> {
    use slint::{Model as _, ModelRc, VecModel};
    let Some(m) = old
        .as_any()
        .downcast_ref::<VecModel<crate::TLine>>()
        .filter(|m| m.row_count() == rows.len())
    else {
        return Some(ModelRc::new(VecModel::from(rows)));
    };
    for (i, r) in rows.into_iter().enumerate() {
        if m.row_data(i).as_ref() != Some(&r) {
            m.set_row_data(i, r);
        }
    }
    None
}

/// 打點畫面的清單、游標、對象（長的行照畫面寬度切列；狀態列不動）。
pub(crate) fn tap_lines(ui: &LyricsView, t: &crate::tapping::Tapper) {
    use crate::tapping::{BandRow, Kind};
    use slint::{ModelRc, VecModel};
    let k = ui.window().scale_factor().max(0.1);
    let size = ui.window().size();
    let (w, h) = (size.width as f32 / k, size.height as f32 / k);
    let w = if w < 200.0 { 1_200.0 } else { w };
    // 系統列的安全區左右合計（Android 的瀏海、橫向的導覽列；桌面 0）：打點面板往內縮了這麼多
    let w = w - ui.get_safe_sides().max(0.0);
    let lines = t.view().0;
    // 新版（播放器開著）是歌詞帶，陽春版是一列一列的清單
    let current = if ui.global::<crate::Player>().get_on() {
        let (rows, band, current) = band_data(lines, w, h);
        ui.set_tap_band(band);
        if let Some(new) = update_lines(&ui.get_tap_lines(), rows) {
            ui.set_tap_lines(new);
        }
        current
    } else {
        // 給單位用的寬：視窗寬減掉外框 24、行號 44、行頭 8、行尾 22、間距與留白（和 ui/tapping.slint 一致）
        let (rows, current) = crate::tapping::wrap(lines, w - 24.0 - 110.0);
        let rows: Vec<crate::TLine> = rows
            .into_iter()
            .map(|row| {
                let plain = BandRow {
                    row,
                    kind: Kind::Before,
                    y: 0.0,
                    h: 0.0,
                };
                tap_line(plain, false)
            })
            .collect();
        ui.set_tap_lines(ModelRc::new(VecModel::from(rows)));
        current
    };
    // 沒有目前的行（整首打完）是 −1：按「這一行重來」時沒有對象，不能算成第一行
    ui.set_tap_current(current.map_or(-1, |i| i32::try_from(i).unwrap_or(-1)));
    ui.set_tap_seq(ui.get_tap_seq().wrapping_add(1));
    ui.set_tap_target(i32::try_from(t.target()).unwrap_or(1));
}

/// 存進設定資料夾（平板的設定資料夾是路徑；共用的 [`crate::calibration::save`]）。
fn save_calibration(
    dir: &std::path::Path,
    device: &str,
    o: &karastella_core::calibrate::Outcome,
) -> Result<(), String> {
    let cd =
        karastella_core::sandbox::ConfigDir::open(dir, false).map_err(|e| e.code.to_string())?;
    crate::calibration::save(&cd, device, o)
}

/// 打點存檔、自動存寫到哪裡：Android 照工作資料夾（`tablet_settings::write_dir`，PV-316），其他平台照舊（目前的資料夾）。
fn write_dir() -> std::io::Result<std::path::PathBuf> {
    #[cfg(target_os = "android")]
    {
        crate::tablet_settings::write_dir()
    }
    #[cfg(not(target_os = "android"))]
    {
        std::env::current_dir()
    }
}
