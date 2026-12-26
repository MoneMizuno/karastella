//! 音訊焦點與裝置變化的處置（design/player §5.2、§5.8；＋備註：每種情境各自可調）。
//!
//! Java（`PlaybackService`）把系統的訊號換成 [`Event`] 交過來，這裡照設定決定 [`Action`]，並記住「是因為哪個情境才暫停的」——
//! 只有那樣才會自動恢復；你自己按了暫停或播放，記號就清掉（§5.8 的第一條）。恢復時先等約 1 秒、音量由小漸大（播放器那邊做）。
//!
//! 設定鍵（`[player]`，PV-419）：`android_focus_loss`、`android_focus_transient`、`android_focus_duck`、`android_call`、
//! `android_unplug_wired`、`android_unplug_bt`、`android_replug`、`android_alarm`；值與預設見 [`Cfg`]。

use karastella_core::settings::{Layer, Value};

/// 處置的選項（每個情境只開放 §5.8 表上那幾個）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    /// 暫停，不自動恢復
    Pause,
    /// 暫停，結束後（對方停了、掛掉後）恢復
    PauseResume,
    /// 壓低音量，結束後恢復
    Duck,
    /// 不理會（照樣播）
    Ignore,
    /// 不暫停，改從喇叭播，先跳警告
    Warn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Cfg {
    /// 別的 App 長時間拿走焦點：Pause（預設）／PauseResume／Ignore
    pub loss: Mode,
    /// 短暫拿走：PauseResume（預設）／Pause／Ignore
    pub transient: Mode,
    /// 可以壓低音量的插播：Duck（預設）／PauseResume／Ignore
    pub duck: Mode,
    /// 來電、通話中：Pause（預設）／PauseResume／Ignore
    pub call: Mode,
    /// 拔除有線耳機時：Pause（預設）／Warn／Ignore
    pub unplug_wired: Mode,
    /// 藍牙斷線：Pause（預設）／Warn／Ignore
    pub unplug_bt: Mode,
    /// 接回耳機或藍牙：自動繼續（只在剛才因為斷線而暫停時）＝true；不動＝false（預設）
    pub replug_resume: bool,
    /// 鬧鐘：照「短暫拿走」＝None（預設）；暫停不恢復＝Some(Pause)
    pub alarm: Option<Mode>,
}

pub(crate) const DEFAULT: Cfg = Cfg {
    loss: Mode::Pause,
    transient: Mode::PauseResume,
    duck: Mode::Duck,
    call: Mode::Pause,
    unplug_wired: Mode::Pause,
    unplug_bt: Mode::Pause,
    replug_resume: false,
    alarm: None,
};

fn mode_of(v: Option<Value>, allowed: &[(&str, Mode)], default: Mode) -> Mode {
    match v {
        Some(Value::Str(s)) => allowed
            .iter()
            .find(|(k, _)| *k == s)
            .map_or(default, |(_, m)| *m),
        _ => default,
    }
}

/// 從設定層讀（沒有、型別不對、這個情境不開放的值都用預設）。
pub(crate) fn cfg_of(layer: Option<&Layer>) -> Cfg {
    use Mode::{Duck, Ignore, Pause, PauseResume, Warn};
    let get = |k: &str| layer.and_then(|l| crate::tablet_settings::lookup(l, &["player", k]));
    let three = [
        ("pause", Pause),
        ("pause_resume", PauseResume),
        ("ignore", Ignore),
    ];
    let unplug = [("pause", Pause), ("warn", Warn), ("ignore", Ignore)];
    Cfg {
        loss: mode_of(get("android_focus_loss"), &three, DEFAULT.loss),
        transient: mode_of(get("android_focus_transient"), &three, DEFAULT.transient),
        duck: mode_of(
            get("android_focus_duck"),
            &[
                ("duck", Duck),
                ("pause_resume", PauseResume),
                ("ignore", Ignore),
            ],
            DEFAULT.duck,
        ),
        call: mode_of(get("android_call"), &three, DEFAULT.call),
        unplug_wired: mode_of(get("android_unplug_wired"), &unplug, DEFAULT.unplug_wired),
        unplug_bt: mode_of(get("android_unplug_bt"), &unplug, DEFAULT.unplug_bt),
        replug_resume: matches!(get("android_replug"), Some(Value::Str(s)) if s == "resume"),
        alarm: matches!(get("android_alarm"), Some(Value::Str(s)) if s == "pause").then_some(Pause),
    }
}

/// 系統的訊號（Java 換好的字串見 [`Event::parse`]）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Event {
    /// `AUDIOFOCUS_LOSS`
    Loss,
    /// `AUDIOFOCUS_LOSS_TRANSIENT`（不是來電、不是鬧鐘）
    Transient,
    /// `AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK`（只有設定不是「壓低音量」時 Java 才要求收到；是的話系統自己壓低）
    Duck,
    /// 短暫拿走時正在通話或響鈴
    Call,
    /// 短暫拿走時正在響鬧鐘
    Alarm,
    /// `AUDIOFOCUS_GAIN`：插播結束
    Gain,
    /// 長時間拿走焦點的那一方停了（播放設定裡沒有別的 App 在播）
    OthersStopped,
    /// 有線耳機拔掉
    UnplugWired,
    /// 藍牙耳機或喇叭斷線
    UnplugBt,
    /// 接回耳機或藍牙
    Replug,
}

impl Event {
    pub(crate) fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "focus-loss" => Self::Loss,
            "focus-transient" => Self::Transient,
            "focus-duck" => Self::Duck,
            "call" => Self::Call,
            "alarm" => Self::Alarm,
            "focus-gain" => Self::Gain,
            "others-stopped" => Self::OthersStopped,
            "unplug-wired" => Self::UnplugWired,
            "unplug-bt" => Self::UnplugBt,
            "replug" => Self::Replug,
            _ => return None,
        })
    }
}

/// 是因為哪一類情境才暫停（或壓低）的：決定之後的哪個訊號可以恢復。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Why {
    /// 長時間拿走（對方停了才恢復）
    Loss,
    /// 短暫拿走、來電、鬧鐘（插播結束才恢復）
    Transient,
    /// 壓低了音量（插播結束恢復音量）
    Ducked,
    /// 斷線（接回時才可能恢復）
    Unplug,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    None,
    Pause,
    /// 壓低音量
    Duck,
    /// 音量恢復
    Unduck,
    /// 等約 1 秒、音量由小漸大地繼續播
    Resume,
    /// 照樣播、跳警告（會從喇叭放出來；警告上可以一鍵暫停）
    Warn,
}

/// 照設定與目前的狀態決定處置。`playing`：這一刻在播；`why`：是因為哪一類情境才暫停或壓低的（沒有＝None）。
/// 回傳處置與新的 `why`。
pub(crate) fn decide(
    cfg: &Cfg,
    ev: Event,
    playing: bool,
    why: Option<Why>,
) -> (Action, Option<Why>) {
    // 暫停／壓低時記下原因；照樣播時不記
    let hold = |m: Mode, resumable: Why| -> (Action, Option<Why>) {
        if !playing {
            return (Action::None, why);
        }
        match m {
            Mode::Pause => (Action::Pause, None),
            Mode::PauseResume => (Action::Pause, Some(resumable)),
            Mode::Duck => (Action::Duck, Some(Why::Ducked)),
            Mode::Warn => (Action::Warn, why),
            Mode::Ignore => (Action::None, why),
        }
    };
    match ev {
        Event::Loss => hold(cfg.loss, Why::Loss),
        Event::Transient => hold(cfg.transient, Why::Transient),
        Event::Duck => hold(cfg.duck, Why::Transient),
        Event::Call => hold(cfg.call, Why::Transient),
        Event::Alarm => hold(cfg.alarm.unwrap_or(cfg.transient), Why::Transient),
        Event::Gain => match why {
            Some(Why::Transient) if !playing => (Action::Resume, None),
            Some(Why::Ducked) => (Action::Unduck, None),
            _ => (Action::None, why),
        },
        Event::OthersStopped => match why {
            Some(Why::Loss) if !playing => (Action::Resume, None),
            _ => (Action::None, why),
        },
        Event::UnplugWired => {
            let (a, w) = hold(cfg.unplug_wired, Why::Unplug);
            // 斷線暫停一律記下（接回時要不要繼續由 replug 決定）
            (
                a,
                if a == Action::Pause {
                    Some(Why::Unplug)
                } else {
                    w
                },
            )
        }
        Event::UnplugBt => {
            let (a, w) = hold(cfg.unplug_bt, Why::Unplug);
            (
                a,
                if a == Action::Pause {
                    Some(Why::Unplug)
                } else {
                    w
                },
            )
        }
        Event::Replug => match why {
            Some(Why::Unplug) if cfg.replug_resume && !playing => (Action::Resume, None),
            Some(Why::Unplug) => (Action::None, None),
            _ => (Action::None, why),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 寫在設定檔裡的讀得到（鍵一覽沒有這個表格的話，整個表格會被丟掉）。
    #[test]
    fn the_player_table_is_read_from_the_settings_file() {
        let l = karastella_core::settings::parse_global(
            b"[player]\nandroid_call = \"ignore\"\nandroid_unplug_bt = \"warn\"\nandroid_replug = \"resume\"\n",
        );
        let c = cfg_of(Some(&l.layer));
        assert_eq!(
            (c.call, c.unplug_bt, c.replug_resume),
            (Mode::Ignore, Mode::Warn, true)
        );
    }

    #[test]
    fn defaults_follow_mainstream_players() {
        let c = DEFAULT;
        // 別的 App 開始播：暫停、不自動恢復
        assert_eq!(decide(&c, Event::Loss, true, None), (Action::Pause, None));
        assert_eq!(
            decide(&c, Event::OthersStopped, false, None),
            (Action::None, None)
        );
        // 導航語音：暫停，結束後恢復
        let (a, w) = decide(&c, Event::Transient, true, None);
        assert_eq!((a, w), (Action::Pause, Some(Why::Transient)));
        assert_eq!(decide(&c, Event::Gain, false, w), (Action::Resume, None));
        // 通知音：壓低、結束後恢復音量
        let (a, w) = decide(&c, Event::Duck, true, None);
        assert_eq!((a, w), (Action::Duck, Some(Why::Ducked)));
        assert_eq!(decide(&c, Event::Gain, true, w), (Action::Unduck, None));
        // 來電：暫停不恢復
        let (a, w) = decide(&c, Event::Call, true, None);
        assert_eq!((a, w), (Action::Pause, None));
        assert_eq!(decide(&c, Event::Gain, false, w), (Action::None, None));
        // 鬧鐘照「短暫拿走」
        assert_eq!(
            decide(&c, Event::Alarm, true, None),
            (Action::Pause, Some(Why::Transient))
        );
        // 拔耳機、藍牙斷線：暫停；接回不動
        let (a, w) = decide(&c, Event::UnplugWired, true, None);
        assert_eq!((a, w), (Action::Pause, Some(Why::Unplug)));
        assert_eq!(decide(&c, Event::Replug, false, w), (Action::None, None));
        assert_eq!(decide(&c, Event::UnplugBt, true, None).0, Action::Pause);
    }

    #[test]
    fn only_resumes_what_the_scenario_paused() {
        let c = DEFAULT;
        // 你自己暫停的（沒有記號）：插播結束不會自己播
        assert_eq!(decide(&c, Event::Gain, false, None), (Action::None, None));
        // 本來就沒在播：插播不記號
        assert_eq!(
            decide(&c, Event::Transient, false, None),
            (Action::None, None)
        );
        // 接回只在因為斷線而暫停時繼續
        let c = Cfg {
            replug_resume: true,
            ..DEFAULT
        };
        assert_eq!(
            decide(&c, Event::Replug, false, Some(Why::Unplug)),
            (Action::Resume, None)
        );
        assert_eq!(decide(&c, Event::Replug, false, None), (Action::None, None));
    }

    #[test]
    fn each_scenario_can_be_changed() {
        let c = Cfg {
            loss: Mode::PauseResume,
            call: Mode::Ignore,
            unplug_wired: Mode::Warn,
            alarm: Some(Mode::Pause),
            ..DEFAULT
        };
        let (a, w) = decide(&c, Event::Loss, true, None);
        assert_eq!((a, w), (Action::Pause, Some(Why::Loss)));
        assert_eq!(
            decide(&c, Event::OthersStopped, false, w),
            (Action::Resume, None)
        );
        assert_eq!(decide(&c, Event::Call, true, None), (Action::None, None));
        assert_eq!(
            decide(&c, Event::UnplugWired, true, None),
            (Action::Warn, None)
        );
        assert_eq!(decide(&c, Event::Alarm, true, None), (Action::Pause, None));
    }

    #[test]
    fn settings_values_outside_a_scenario_fall_back() {
        assert_eq!(cfg_of(None), DEFAULT);
        let mut l = Layer::default();
        for (k, v) in [
            ("android_focus_loss", "pause_resume"),
            // 「壓低」不是「長時間拿走」的選項：用預設
            ("android_focus_transient", "duck"),
            ("android_unplug_bt", "warn"),
            ("android_replug", "resume"),
            ("android_alarm", "pause"),
        ] {
            l.values.insert(
                vec!["player".to_string(), k.to_string()],
                Value::Str(v.to_string()),
            );
        }
        let c = cfg_of(Some(&l));
        assert_eq!(c.loss, Mode::PauseResume);
        assert_eq!(c.transient, Mode::PauseResume);
        assert_eq!(c.unplug_bt, Mode::Warn);
        assert!(c.replug_resume);
        assert_eq!(c.alarm, Some(Mode::Pause));
        assert_eq!(Event::parse("focus-gain"), Some(Event::Gain));
        assert_eq!(Event::parse("x"), None);
    }
}
