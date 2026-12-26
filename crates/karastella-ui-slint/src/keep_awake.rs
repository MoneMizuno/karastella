//! 螢幕常亮（design/player §5.1、§5.7 A-1）：浮動歌詞開著時讓螢幕不逾時關掉。
//!
//! 「畫面亮著、不在鎖定畫面」交給系統：浮動歌詞那個視窗帶「保持螢幕亮著」的旗標，鎖定畫面時系統不畫別的 App 的浮動視窗，
//! 旗標跟著失效。這裡只算「旗標要不要帶」：設定開著（或這一次被通知、快速設定改過）、暫停沒有超過設定的時間、
//! 電量條件（選用，預設關）都成立才帶。判斷是純函式，Android 的浮動歌詞行程每半秒問一次（`OverlayService` 的輪詢）。
//!
//! 設定鍵（`[overlay]`，PV-418）：`android_keep_awake`（預設開）、`android_keep_awake_pause_min`（暫停幾分鐘後不再保持；
//! 預設 10，0＝一直保持）、`android_keep_awake_battery`（電量低且沒在充電時不保持；預設關）、
//! `android_keep_awake_battery_pct`（門檻，預設 15）。

use std::sync::OnceLock;
use std::sync::atomic::{AtomicI8, AtomicU64, Ordering};
use std::time::Instant;

use karastella_core::settings::{Layer, Value};

/// 設定（PV-418 的預設：開、暫停 10 分鐘、電量條件關、15%）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Cfg {
    pub on: bool,
    /// 暫停幾分鐘後不再保持（0＝一直保持）。
    pub pause_min: u32,
    pub battery: bool,
    pub battery_pct: u8,
}

pub(crate) const DEFAULT: Cfg = Cfg {
    on: true,
    pause_min: 10,
    battery: false,
    battery_pct: 15,
};

/// 暫停時間可選的值（分鐘；0＝一直保持）。設定檔裡別的值照最接近的處理不另外猜：不在清單裡就用預設。
pub(crate) const PAUSE_STEPS: [u32; 5] = [1, 5, 10, 30, 0];
/// 電量門檻可選的值（%）。
pub(crate) const BATTERY_STEPS: [u8; 5] = [5, 10, 15, 20, 30];

/// 從設定層讀（沒有、型別不對、不在可選的值裡就用預設）。
pub(crate) fn cfg_of(layer: Option<&Layer>) -> Cfg {
    let get = |k: &str| layer.and_then(|l| crate::tablet_settings::lookup(l, &["overlay", k]));
    let int = |k: &str| match get(k) {
        Some(Value::Int(v)) => Some(v),
        _ => None,
    };
    Cfg {
        on: !matches!(get("android_keep_awake"), Some(Value::Bool(false))),
        pause_min: int("android_keep_awake_pause_min")
            .and_then(|v| u32::try_from(v).ok())
            .filter(|v| PAUSE_STEPS.contains(v))
            .unwrap_or(DEFAULT.pause_min),
        battery: matches!(get("android_keep_awake_battery"), Some(Value::Bool(true))),
        battery_pct: int("android_keep_awake_battery_pct")
            .and_then(|v| u8::try_from(v).ok())
            .filter(|v| BATTERY_STEPS.contains(v))
            .unwrap_or(DEFAULT.battery_pct),
    }
}

/// 電量（%、有沒有在充電）；讀不到時 None（不套電量條件）。
#[derive(Clone, Copy, Debug)]
pub(crate) struct Battery {
    pub pct: u8,
    pub charging: bool,
}

/// 開關這一次的值：通知的動作、快速設定那一格改的（`Some`）；`None`＝照設定。關掉浮動歌詞後回到設定值。
pub(crate) fn switch(cfg: &Cfg, session: Option<bool>) -> bool {
    session.unwrap_or(cfg.on)
}

/// 旗標要不要帶。`paused_ms`：暫停（或還沒開始播）多久了，`None`＝正在播。
pub(crate) fn keep(
    cfg: &Cfg,
    session: Option<bool>,
    paused_ms: Option<u64>,
    battery: Option<Battery>,
) -> bool {
    if !switch(cfg, session) {
        return false;
    }
    if let Some(ms) = paused_ms
        && cfg.pause_min > 0
        && ms >= u64::from(cfg.pause_min) * 60_000
    {
        return false;
    }
    if cfg.battery
        && let Some(b) = battery
        && !b.charging
        && b.pct < cfg.battery_pct
    {
        return false;
    }
    true
}

// ── 浮動歌詞行程裡的狀態（繪製執行緒寫「在播」、Java 的輪詢讀）──

static EPOCH: OnceLock<Instant> = OnceLock::new();
/// 最後一次看到「在播」的時刻（距 EPOCH 的毫秒＋1；0＝這一次還沒播過）。
static LAST_PLAY: AtomicU64 = AtomicU64::new(0);
/// 浮動歌詞打開的時刻（同上的寫法）：沒播過時從這裡算暫停多久。
static OPENED: AtomicU64 = AtomicU64::new(0);
/// 這一次的開關（-1＝照設定、0＝關、1＝開）。
static SESSION: AtomicI8 = AtomicI8::new(-1);

fn now_ms() -> u64 {
    let e = EPOCH.get_or_init(Instant::now);
    u64::try_from(e.elapsed().as_millis()).unwrap_or(u64::MAX - 1) + 1
}

/// 浮動歌詞打開了：這一次的開關回到照設定、暫停從現在算。
pub(crate) fn opened() {
    OPENED.store(now_ms(), Ordering::SeqCst);
    LAST_PLAY.store(0, Ordering::SeqCst);
    SESSION.store(-1, Ordering::SeqCst);
}

/// 正在播（繪製執行緒每格呼叫）。
pub(crate) fn note_playing() {
    LAST_PLAY.store(now_ms(), Ordering::Relaxed);
}

/// 暫停多久了（最後一次在播之後；沒播過從打開時算）；剛剛還在播（1 秒內）＝`None`。
pub(crate) fn paused_ms() -> Option<u64> {
    let now = now_ms();
    let last = LAST_PLAY.load(Ordering::Relaxed);
    let since = if last == 0 {
        OPENED.load(Ordering::SeqCst)
    } else {
        last
    };
    let d = now.saturating_sub(since);
    (last == 0 || d > 1_000).then_some(d)
}

pub(crate) fn session() -> Option<bool> {
    match SESSION.load(Ordering::SeqCst) {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

/// 通知的動作、快速設定那一格：這一次的開關反過來（回傳反過來之後的值）。
pub(crate) fn toggle(cfg: &Cfg) -> bool {
    let on = !switch(cfg, session());
    SESSION.store(i8::from(on), Ordering::SeqCst);
    on
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: Battery = Battery {
        pct: 80,
        charging: false,
    };

    #[test]
    fn keeps_on_while_playing_and_until_the_pause_timeout() {
        let c = DEFAULT;
        assert!(keep(&c, None, None, Some(FULL)));
        assert!(keep(&c, None, Some(9 * 60_000), Some(FULL)));
        assert!(!keep(&c, None, Some(10 * 60_000), Some(FULL)));
        // 0＝一直保持
        let always = Cfg { pause_min: 0, ..c };
        assert!(keep(&always, None, Some(24 * 3_600_000), None));
    }

    #[test]
    fn setting_off_or_switched_off_this_time() {
        let off = Cfg {
            on: false,
            ..DEFAULT
        };
        assert!(!keep(&off, None, None, None));
        // 這一次打開（快速設定）蓋過設定；這一次關掉也蓋過
        assert!(keep(&off, Some(true), None, None));
        assert!(!keep(&DEFAULT, Some(false), None, None));
    }

    #[test]
    fn battery_rule_is_opt_in_and_ignored_while_charging() {
        let low = Battery {
            pct: 14,
            charging: false,
        };
        // 預設關：電量低照樣保持
        assert!(keep(&DEFAULT, None, None, Some(low)));
        let c = Cfg {
            battery: true,
            ..DEFAULT
        };
        assert!(!keep(&c, None, None, Some(low)));
        assert!(keep(
            &c,
            None,
            None,
            Some(Battery {
                pct: 15,
                charging: false
            })
        ));
        assert!(keep(
            &c,
            None,
            None,
            Some(Battery {
                pct: 5,
                charging: true
            })
        ));
        // 讀不到電量：不套電量條件
        assert!(keep(&c, None, None, None));
    }

    #[test]
    fn settings_out_of_the_list_fall_back_to_defaults() {
        assert_eq!(cfg_of(None), DEFAULT);
        let mut l = Layer::default();
        for (k, v) in [
            ("android_keep_awake", Value::Bool(false)),
            ("android_keep_awake_pause_min", Value::Int(7)),
            ("android_keep_awake_battery", Value::Bool(true)),
            ("android_keep_awake_battery_pct", Value::Int(20)),
        ] {
            l.values
                .insert(vec!["overlay".to_string(), k.to_string()], v);
        }
        let c = cfg_of(Some(&l));
        assert_eq!(
            c,
            Cfg {
                on: false,
                pause_min: 10,
                battery: true,
                battery_pct: 20
            }
        );
    }
}
