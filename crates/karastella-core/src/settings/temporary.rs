//! 暫時的進階開關（settings.md §8.16 `[advanced]`）：只能在設定檔裡手動打開、畫面上沒有，開了之後會自己關掉。
//!
//! 目前只有一個：`unlimited_project_sources`＝不檢查專案檔裡原始歌詞檔的合計大小（project-format §2.1）。
//! 那個上限是擋惡意檔案用的，忘了關回去等於一直沒有保護，所以：
//! - 打開後第一次啟動時記下時刻；滿 [`MAX_DAYS`] 天自動關掉；
//! - 打開期間 Studio 累計 [`MAX_CRASHES`] 次沒有正常結束，也自動關掉（可能就是這個開關造成的）；
//! - 時刻記不下來（設定資料夾不能寫）時不生效——否則永遠不會過期。

use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value as Json, json};

use super::Value;
use super::edit::Change;
use super::files::{load_ui_state, save_ui_state};
use super::store;
use crate::sandbox::ConfigDir;

/// 設定鍵。
pub const KEY: [&str; 2] = ["advanced", "unlimited_project_sources"];
/// 開幾天之後自動關掉。
pub const MAX_DAYS: u64 = 7;
/// 開著的期間累計幾次沒有正常結束就自動關掉。
pub const MAX_CRASHES: u64 = 3;
/// 介面狀態（`state/ui.json`）裡記時刻與次數的鍵。
const STATE_KEY: &str = "temporary_unlimited_project_sources";

/// 啟動時看完的結果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// 沒有打開（或記不下時刻，不生效）。
    Off,
    /// 打開中：這次執行不檢查合計大小。
    On,
    /// 滿了天數，已經關掉（設定檔的那個鍵也拿掉了）。
    ExpiredByTime,
    /// 沒有正常結束太多次，已經關掉。
    ExpiredByCrashes,
}

impl Outcome {
    /// 給 Python 的字串。
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Outcome::Off => "off",
            Outcome::On => "on",
            Outcome::ExpiredByTime => "expired_time",
            Outcome::ExpiredByCrashes => "expired_crashes",
        }
    }
}

/// 照記下的時刻與次數決定（純邏輯）；回傳結果與要記回去的（時刻, 次數）。`saved`＝之前記的（沒有＝剛打開）。
fn decide(saved: Option<(u64, u64)>, crashed: bool, now: u64) -> (Outcome, (u64, u64)) {
    let Some((since, crashes)) = saved else {
        // 剛打開：上一次的不正常結束和它無關，不算
        return (Outcome::On, (now, 0));
    };
    // 時鐘被調回去：當作剛開始，不會因此永遠不過期
    let since = since.min(now);
    let crashes = crashes.saturating_add(u64::from(crashed));
    let out = if crashes >= MAX_CRASHES {
        Outcome::ExpiredByCrashes
    } else if now - since >= MAX_DAYS * 86_400 {
        Outcome::ExpiredByTime
    } else {
        Outcome::On
    };
    (out, (since, crashes))
}

/// Studio 啟動時叫一次（`crashed`＝上一次沒有正常結束），並把結果套用到讀寫專案檔的上限。
pub fn at_start(dir: &ConfigDir, crashed: bool, now: SystemTime) -> Outcome {
    let out = check(dir, crashed, now);
    crate::project::container::set_unlimited_sources(out == Outcome::On);
    out
}

fn check(dir: &ConfigDir, crashed: bool, now: SystemTime) -> Outcome {
    let on = matches!(store::load(dir).layer.get(&KEY), Some(Value::Bool(true)));
    let mut state = load_ui_state(dir, now).state;
    if !on {
        // 自己關回去了：下次再打開時重新算
        if state.remove(STATE_KEY).is_some() {
            let _ = save_ui_state(dir, &state);
        }
        return Outcome::Off;
    }
    let secs = now.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let saved = state.get(STATE_KEY).and_then(|v| {
        Some((
            v.get("since").and_then(Json::as_u64)?,
            v.get("crashes").and_then(Json::as_u64)?,
        ))
    });
    let (out, (since, crashes)) = decide(saved, crashed, secs);
    if out == Outcome::On {
        state.insert(
            STATE_KEY.into(),
            json!({"since": since, "crashes": crashes}),
        );
        return if save_ui_state(dir, &state).is_ok() {
            out
        } else {
            Outcome::Off
        };
    }
    // 先拿掉設定檔的鍵；拿不掉時紀錄留著，下次啟動一樣是過期
    if store::save(dir, &[Change::reset(&KEY)]).is_ok() {
        state.remove(STATE_KEY);
        let _ = save_ui_state(dir, &state);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: u64 = 86_400;

    #[test]
    fn it_expires_by_time_or_by_crashes() {
        // 剛打開：記下時刻；上一次的不正常結束不算
        assert_eq!(decide(None, true, 1_000), (Outcome::On, (1_000, 0)));
        let at = |days: u64, crashes, crashed| {
            decide(Some((1_000, crashes)), crashed, 1_000 + days * DAY).0
        };
        assert_eq!(at(6, 0, false), Outcome::On);
        assert_eq!(at(7, 0, false), Outcome::ExpiredByTime);
        assert_eq!(at(0, 1, true), Outcome::On);
        assert_eq!(at(0, 2, true), Outcome::ExpiredByCrashes);
        assert_eq!(at(0, 2, false), Outcome::On);
    }

    #[test]
    fn a_clock_moved_back_does_not_keep_it_forever() {
        // 記的時刻在未來：改從現在算起，七天後照樣過期
        let (out, (since, _)) = decide(Some((9_000_000, 0)), false, 5_000);
        assert_eq!((out, since), (Outcome::On, 5_000));
        assert_eq!(
            decide(Some((since, 0)), false, 5_000 + 7 * DAY).0,
            Outcome::ExpiredByTime
        );
    }
}
