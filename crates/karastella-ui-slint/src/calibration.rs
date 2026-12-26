//! 延遲校正（tap-flow §4）：滴答聲的輸出流、收按鍵、交給核心配對與判定、照輸出裝置記進設定。
//! 平板的打點畫面與 Studio Rust 版共用；說法與存法和 Qt 版 Studio 的 `calibration.py` 一樣。

use std::time::{Duration, Instant};

use karastella_audio::events::Events;
use karastella_audio::player::{Command, Player, output_format};

/// 滴答聲（和 Qt 版 Studio 一樣：預備拍 4 下、計數 16 下、間隔 0.8 秒、前留 1 秒、後留 1.5 秒）。
pub const COUNT_IN: u32 = 4;
pub const COUNT: u32 = 16;
pub const INTERVAL_MS: u32 = 800;
pub const LEAD_MS: u32 = 1_000;
pub const TAIL_MS: u32 = 1_500;
/// 同一個設定檔最多記幾個裝置的校正量
pub const MAX_ENTRIES: usize = 64;
/// 最多記幾種手把（settings §8.8）
pub const MAX_PADS: usize = 32;

/// 校正中：滴答聲的輸出流、每一下的位置、收到的按鍵（聽到的滴答聲軌位置）。
pub struct Calibrating {
    player: Player,
    clicks: Vec<f64>,
    taps: Vec<f64>,
    end_ms: f64,
    started: bool,
    ticks: u32,
}

/// 量到哪裡了（[`Calibrating::poll`]）。
pub enum Progress {
    /// 輸出流先空轉 1 秒（和播歌一樣，PV-138）
    Warming,
    /// 預備拍第幾下（0 起：還沒開始響）
    CountIn(usize),
    /// 計數的第幾下
    Count(usize),
    /// 放完了：核心的判定
    Done(karastella_core::calibrate::Outcome),
}

impl Calibrating {
    /// 開系統預設輸出裝置、產生滴答聲軌（還沒開始放：[`Self::poll`] 空轉 1 秒才放）。錯誤是給人看的原因。
    pub fn start() -> Result<Self, String> {
        Self::start_on(None)
    }

    /// 同 [`Self::start`]，但用 `device`（[`karastella_audio::player::DeviceInfo::id`]；None＝系統預設）放滴答聲
    /// （Qt 版 Studio 的校正對話框可以選裝置，Rust 版照做）。
    pub fn start_on(device: Option<&str>) -> Result<Self, String> {
        let (rate, _) = output_format(device).map_err(|e| e.to_string())?;
        let (pcm, clicks) = karastella_audio::clicks::click_track(
            rate,
            COUNT_IN,
            COUNT,
            INTERVAL_MS,
            LEAD_MS,
            TAIL_MS,
        );
        let end_ms = pcm.frames() as f64 * 1000.0 / f64::from(pcm.sample_rate.max(1));
        let player = Player::open(
            pcm,
            device,
            Duration::from_secs(10),
            std::sync::Arc::new(Events::new(None)),
        )
        .map_err(|e| e.to_string())?;
        Ok(Self {
            player,
            clicks,
            taps: Vec::new(),
            end_ms,
            started: false,
            ticks: 0,
        })
    }

    /// 收一下：按下的那一刻先讀時鐘，記下這一下聽到的滴答聲軌位置（不扣校正）。
    pub fn tap(&mut self) {
        self.tap_at(None);
    }

    /// 同 [`Self::tap`]，`at`：別的執行緒記下的按下時刻（遊戲手把）；None＝現在。
    pub fn tap_at(&mut self, at: Option<Instant>) {
        let now = match at {
            None => self.player.now_ns(),
            Some(at) => self.player.ns_at(at),
        };
        if let Some(p) = self.player.clock().heard_at(now, 0) {
            self.taps.push(self.player.clock().frame_to_ms(p.frame));
        }
    }

    /// 收到幾下了。
    #[must_use]
    pub fn taps(&self) -> usize {
        self.taps.len()
    }

    /// 每 100 ms 叫一次：前 10 次空轉，之後回報響到第幾下；放完時交給核心配對與判定（之後就不要再叫）。
    pub fn poll(&mut self) -> Progress {
        self.ticks += 1;
        if !self.started {
            if self.ticks >= 10 {
                self.player.send(Command::Play);
                self.started = true;
            }
            return Progress::Warming;
        }
        let pos = self
            .player
            .position()
            .map_or(0.0, |p| self.player.clock().frame_to_ms(p.frame));
        if pos + 50.0 < self.end_ms {
            let done = self.clicks.iter().filter(|&&x| x <= pos).count();
            return if done <= COUNT_IN as usize {
                Progress::CountIn(done)
            } else {
                Progress::Count(done - COUNT_IN as usize)
            };
        }
        Progress::Done(karastella_core::calibrate::analyze(
            &self.clicks,
            COUNT_IN as usize,
            &self.taps,
            &karastella_core::calibrate::Plan::default(),
        ))
    }
}

/// 進度的說法（`ctx`：翻譯的情境；Qt 版 Studio 是 Calibration，平板是 TapTablet，兩邊原文一樣）。
#[must_use]
pub fn progress_text(ctx: &str, p: &Progress) -> String {
    match p {
        Progress::Warming | Progress::CountIn(_) => {
            let n = if let Progress::CountIn(n) = p { *n } else { 0 };
            crate::tf(
                ctx,
                "預備拍 {0}／{1}",
                &[&n.to_string(), &COUNT_IN.to_string()],
            )
        }
        Progress::Count(n) => {
            crate::tf(ctx, "第 {0}／{1} 下", &[&n.to_string(), &COUNT.to_string()])
        }
        Progress::Done(_) => String::new(),
    }
}

/// 校正結果的說明（和 Studio 的 calibration.py 同一套說法）。
#[must_use]
pub fn result_text(o: &karastella_core::calibrate::Outcome) -> String {
    use karastella_core::calibrate::Verdict;
    let c = |src: &str, args: &[&str]| crate::tf("Calibration", src, args);
    match o.verdict {
        Verdict::TooFew => c(
            "有效次數不足（{0} 次；漏按 {1}、多按 {2}）：請重測。",
            &[
                &o.valid.to_string(),
                &o.missed.to_string(),
                &o.extra.to_string(),
            ],
        ),
        Verdict::OutOfRange => c(
            "延遲可能超過 650 ms，無法準確量測：建議改用有線裝置後重新量測。",
            &[],
        ),
        Verdict::Ok | Verdict::Jittery => {
            let late = -o.offset_ms;
            let how = if late >= 0.0 {
                c("您平均比聲音晚 {0} ms 按下", &[&format!("{late:.0}")])
            } else {
                c("您平均比聲音早 {0} ms 按下", &[&format!("{:.0}", -late)])
            };
            let mut t = c(
                "校正 {0} ms（{1}）、抖動 ±{2} ms（{3} 次）",
                &[
                    &signed(o.offset_ms),
                    &how,
                    &format!("{:.0}", o.jitter_ms),
                    &o.valid.to_string(),
                ],
            );
            if o.verdict == Verdict::Jittery {
                t.push('\n');
                t.push_str(&c("抖動偏大，建議重測或改用有線裝置。", &[]));
            }
            if o.range_signs == 1 {
                t.push('\n');
                t.push_str(&c(
                    "有一個「可能超出量測範圍」的跡象（例如節拍停止後仍多按一次），請留意。",
                    &[],
                ));
            }
            t
        }
    }
}

/// 把這次的校正量照裝置存進設定資料夾的 `karastella.toml`（`audio.calibration`，和 Studio 的寫法一樣：
/// 同一個裝置只留最新的一筆、最多 64 筆；經核心的設定模組，保留手寫的樣子）。
pub fn save(
    cd: &karastella_core::sandbox::ConfigDir,
    device: &str,
    o: &karastella_core::calibrate::Outcome,
) -> Result<(), String> {
    use karastella_core::settings::Value;
    keep(
        cd,
        ["audio", "calibration"],
        MAX_ENTRIES,
        ("device", device),
        o.offset_ms,
        o.jitter_ms,
        [("keyboard", Value::Str(String::new()))],
    )
}

/// 記下這一種手把的校正量比鍵盤多多少（`tap.gamepad_calibration`；quick-tap §3.2）：同一種只留最新的一筆。
pub fn save_pad(
    cd: &karastella_core::sandbox::ConfigDir,
    pad: &str,
    name: &str,
    offset_ms: f64,
    jitter_ms: f64,
) -> Result<(), String> {
    use karastella_core::settings::Value;
    keep(
        cd,
        ["tap", "gamepad_calibration"],
        MAX_PADS,
        ("pad", pad),
        offset_ms,
        jitter_ms,
        [("name", Value::Str(name.to_string()))],
    )
}

/// 清單 `path` 換上一筆：`id`（欄位, 值）相同的舊的拿掉，新的放最後，最多留 `most` 筆。
fn keep<const N: usize>(
    cd: &karastella_core::sandbox::ConfigDir,
    path: [&str; 2],
    most: usize,
    id: (&str, &str),
    offset_ms: f64,
    jitter_ms: f64,
    more: [(&str, karastella_core::settings::Value); N],
) -> Result<(), String> {
    use karastella_core::settings::Value;
    use karastella_core::settings::edit::Change;
    let loaded = karastella_core::settings::store::load(cd);
    let same = |e: &Value| matches!(e, Value::Table(t) if matches!(t.get(id.0), Some(Value::Str(d)) if d == id.1));
    let mut entries: Vec<Value> = match loaded.layer.get(&path) {
        Some(Value::List(v)) => v.iter().filter(|e| !same(e)).cloned().collect(),
        _ => Vec::new(),
    };
    let round1 = |x: f64| Value::Float((x * 10.0).round() / 10.0);
    let mut t = std::collections::BTreeMap::new();
    t.insert(id.0.to_string(), Value::Str(id.1.to_string()));
    t.insert("offset_ms".to_string(), round1(offset_ms));
    t.insert("jitter_ms".to_string(), round1(jitter_ms));
    t.insert("date".to_string(), Value::Str(today_utc()));
    t.extend(more.map(|(k, v)| (k.to_string(), v)));
    entries.push(Value::Table(t));
    let skip = entries.len().saturating_sub(most);
    let entries: Vec<Value> = entries.into_iter().skip(skip).collect();
    karastella_core::settings::store::save(cd, &[Change::set(&path, Value::List(entries))])
        .map_err(|e| format!("{e:?}"))
}

/// 今天的日期（UTC，`YYYY-MM-DD`；校正紀錄的 date）。
fn today_utc() -> String {
    let days = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() / 86_400) as i64;
    // 公曆換算（Howard Hinnant 的 civil_from_days）
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// 延遲校正對話框（Studio）的標題、說明、按鍵區一開始的字與按鈕（`first`：第一顆按鈕是「開始」或「重測」）。
/// Studio 開對話框時與 ui-shots 都用這一份。
pub fn dialog_texts(dlg: &crate::StudioCalibrationDialog) {
    let t = |s: &str| crate::tc("Calibration", "", s);
    dlg.set_window_title(t("延遲校正").into());
    dlg.set_intro(t("按「開始」後，將先播放 4 下預備拍（低音，可跟著按，不計入），再播放 16 下（最後一下為重音）。每一下請在按鍵區按 F 或 J。\n更換耳機或喇叭（尤其是藍牙）後需重新測量；更換鍵盤也可能改變延遲。").into());
    dlg.set_progress(t("按鍵區：按「開始」").into());
    dlg.set_labels(dialog_labels("開始"));
    // 輸出裝置：第一項「系統預設」；Studio 開對話框時接著列出這台電腦的裝置（ui-shots 只有這一項）
    dlg.set_devices(slint::ModelRc::new(slint::VecModel::from(vec![
        slint::SharedString::from(t("系統預設")),
    ])));
    dlg.set_device_index(0);
}

/// 校正的是手把（quick-tap §3.2）時換掉的標題與說明；`keys`：打點用的按鍵。
pub fn pad_texts(dlg: &crate::StudioCalibrationDialog, keys: &str) {
    dlg.set_window_title(crate::tc("Calibration", "", "手把的延遲校正").into());
    dlg.set_intro(crate::tf("Calibration", "按「開始」後，將先播放 4 下預備拍（低音，可跟著按，不計入），再播放 16 下（最後一下為重音）。每一下請按手把的 {0}。\n請先以鍵盤完成此輸出裝置的延遲校正：此處記錄的是手把與鍵盤的差異，日後更換輸出裝置時不需重新測量手把。", &[keys]).into());
}

/// 手把量完之後多的一句：和鍵盤差多少；`diff`：這個輸出裝置還沒用鍵盤校正過時 None。
#[must_use]
pub fn pad_result_text(diff: Option<f64>) -> String {
    match diff {
        Some(d) => crate::tf("Calibration", "手把與鍵盤相差 {0} ms。", &[&signed(d)]),
        None => crate::tc(
            "Calibration",
            "",
            "此輸出裝置尚未以鍵盤校正，無法計算手把與鍵盤的差異。請先完成「播放 ▸ 延遲校正…」。",
        ),
    }
}

/// 帶正負號的整數（減號用「−」）。
#[must_use]
pub fn signed(x: f64) -> String {
    format!("{x:+.0}").replace('-', "−")
}

/// 對話框的三顆按鈕：`first`（開始／重測）、套用、取消。
#[must_use]
pub fn dialog_labels(first: &str) -> slint::ModelRc<slint::SharedString> {
    let t = |s: &str| crate::tc("Calibration", "", s);
    slint::ModelRc::new(slint::VecModel::from(vec![
        slint::SharedString::from(t(first)),
        t("套用").into(),
        crate::tc("Document", "", "取消").into(),
    ]))
}

#[cfg(test)]
// 測試只清自己建的設定資料夾
#[allow(clippy::unwrap_used, clippy::disallowed_methods)]
mod tests {
    use super::*;

    /// 手把的校正：同一種只留最新的一筆，別種留著，最多 32 筆；和輸出裝置的分開記。
    // 讀回來用的是編輯器快速打點的模組（Windows、Android 才編）
    #[cfg(kt_studio)]
    #[test]
    fn a_gamepad_keeps_only_its_latest_offset() {
        use crate::studio_quick::offsets_of;
        use karastella_core::settings::store;
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-tmp")
            .join(format!("calibration-pad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cd = karastella_core::sandbox::ConfigDir::open(&dir, true).unwrap();
        save_pad(&cd, "045e:0b13", "Xbox Wireless Controller", -18.26, 5.0).unwrap();
        save_pad(&cd, "054c:0ce6", "", 7.0, 5.0).unwrap();
        save_pad(&cd, "045e:0b13", "Xbox Wireless Controller", -20.0, 4.0).unwrap();
        let read = || {
            let l = store::load(&cd).layer;
            (
                offsets_of(l.get(&["tap", "gamepad_calibration"])),
                l.get(&["audio", "calibration"]).is_some(),
            )
        };
        let (o, device) = read();
        assert_eq!(o.len(), 2);
        assert!((o["045e:0b13"] + 20.0).abs() < 1e-6 && (o["054c:0ce6"] - 7.0).abs() < 1e-6);
        assert!(!device, "不動輸出裝置的校正");
        for i in 0..MAX_PADS {
            save_pad(&cd, &format!("0000:{i:04x}"), "", 1.0, 1.0).unwrap();
        }
        let (o, _) = read();
        assert_eq!(o.len(), MAX_PADS);
        assert!(!o.contains_key("045e:0b13"), "最舊的先拿掉");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_difference_is_written_with_a_sign() {
        assert_eq!(signed(-18.4), "−18");
        assert_eq!(signed(7.0), "+7");
        assert!(pad_result_text(Some(-18.0)).contains("−18 ms"));
        assert!(pad_result_text(None).contains("尚未以鍵盤校正"));
    }
}
