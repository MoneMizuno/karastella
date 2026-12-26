//! Studio Rust 版的「播放 ▸ 速度 ▸ 自訂…」（play.speed.custom；Qt 版 `transport.py` 的 `custom_speed`）。
//!
//! 小對話框：「速度（0.5×～1.5×）：」＋小數兩位的數字框（上下小鈕與上下鍵一次 0.05、滾輪在有焦點時才調）＋確定、取消。
//! 確定時照兩位小數交給主視窗套用（主視窗設速率、寫狀態列、速度選單的勾選）；範圍外的值夾到範圍裡；看不懂的字不套用。

use std::rc::Rc;

use slint::ComponentHandle;

/// 速度的範圍（Qt 版 `MIN_SPEED`、`MAX_SPEED`）。
pub const MIN_SPEED: f64 = 0.5;
pub const MAX_SPEED: f64 = 1.5;
/// 上下小鈕一次多少（Qt 版 `step=0.05`）。
pub const STEP: f64 = 0.05;

fn tt(src: &str) -> String {
    crate::tc("Transport", "", src)
}

/// 「1.25×」的寫法（Qt 版 `speed_text`：`{v:g}`，多餘的 0 不寫）。
#[must_use]
pub fn speed_text(v: f64) -> String {
    let s = format!("{v:.2}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    crate::tf("Transport", "{0}×", &[s])
}

/// 照兩位小數、夾在範圍裡。
#[must_use]
pub fn clamp_speed(v: f64) -> f64 {
    (v.clamp(MIN_SPEED, MAX_SPEED) * 100.0).round() / 100.0
}

/// 打的字（可以帶 ×、x、全形數字）→ 速度；看不懂時 None。
#[must_use]
pub fn parse_speed(text: &str) -> Option<f64> {
    let t: String = text
        .trim()
        .chars()
        .map(|c| match c {
            '０'..='９' => {
                char::from_u32(u32::from(c) - u32::from('０') + u32::from('0')).unwrap_or(c)
            }
            '．' => '.',
            c => c,
        })
        .filter(|c| !matches!(c, '×' | 'x' | 'X' | ' '))
        .collect();
    let v: f64 = t.parse().ok()?;
    v.is_finite().then(|| clamp_speed(v))
}

/// 數字框裡的寫法（兩位小數）。
#[must_use]
pub fn field_text(v: f64) -> String {
    format!("{:.2}", clamp_speed(v))
}

/// 主視窗交給對話框的東西。
pub struct Host {
    /// 目前的速度
    pub rate: Rc<dyn Fn() -> f64>,
    /// 按了確定：套用這個速度
    pub apply: Rc<dyn Fn(f64)>,
}

/// 自訂速度的對話框（主視窗開一個）。
pub struct Speed {
    host: Host,
    win: crate::StudioSpeedDialog,
}

impl Speed {
    pub fn new(host: Host) -> Result<Rc<Speed>, slint::PlatformError> {
        let win = crate::StudioSpeedDialog::new()?;
        let p = crate::plain;
        win.set_window_title(tt("自訂速度").into());
        win.set_label(
            crate::tf(
                "Transport",
                "速度（{0}～{1}）：",
                &[&speed_text(MIN_SPEED), &speed_text(MAX_SPEED)],
            )
            .into(),
        );
        win.set_ok_text(p(&crate::tc("Options", "", "確定")).into());
        win.set_cancel_text(p(&crate::tc("Options", "", "取消")).into());
        let s = Rc::new(Speed { host, win });
        let w = Rc::downgrade(&s);
        s.win.on_nudge(move |d| {
            if let Some(s) = w.upgrade() {
                s.nudge(d);
            }
        });
        let w = Rc::downgrade(&s);
        s.win.on_ok(move || {
            if let Some(s) = w.upgrade() {
                s.ok();
            }
        });
        let w = Rc::downgrade(&s);
        s.win.on_cancel(move || {
            if let Some(s) = w.upgrade() {
                let _ = crate::window_stack::hide(&s.win);
            }
        });
        Ok(s)
    }

    /// 開：數字框放目前的速度。
    pub fn show(&self) {
        self.win.set_value(field_text((self.host.rate)()).into());
        self.win.set_invalid(false);
        let _ = crate::window_stack::show(&self.win);
    }

    fn nudge(&self, d: i32) {
        let cur = parse_speed(&self.win.get_value()).unwrap_or_else(|| (self.host.rate)());
        self.win
            .set_value(field_text(cur + f64::from(d) * STEP).into());
        self.win.set_invalid(false);
    }

    /// 確定：看得懂就套用並關掉；看不懂就標紅、不關。
    pub fn ok(&self) {
        match parse_speed(&self.win.get_value()) {
            Some(v) => {
                (self.host.apply)(v);
                let _ = crate::window_stack::hide(&self.win);
            }
            None => self.win.set_invalid(true),
        }
    }

    /// 測試用：`speed.value:<字>` 填字、`speed.nudge:<±1>`、`speed.ok`、`speed.cancel`、`speed.dump`。
    pub fn test_command(&self, cmd: &str) -> bool {
        if let Some(v) = cmd.strip_prefix("speed.value:") {
            self.win.set_value(v.into());
        } else if let Some(d) = cmd
            .strip_prefix("speed.nudge:")
            .and_then(|v| v.parse().ok())
        {
            self.nudge(d);
        } else if cmd == "speed.ok" {
            self.ok();
        } else if cmd == "speed.cancel" {
            let _ = crate::window_stack::hide(&self.win);
        } else if cmd == "speed.dump" {
            println!(
                "測試：自訂速度 {}｜{}｜{}",
                self.win.get_label(),
                self.win.get_value(),
                if self.win.get_invalid() {
                    "看不懂"
                } else {
                    "ok"
                }
            );
        } else {
            return false;
        }
        true
    }
}

/// ui-shots 用：目前 1.25。
pub fn shot_dialog() -> Result<crate::StudioSpeedDialog, slint::PlatformError> {
    let s = Speed::new(Host {
        rate: Rc::new(|| 1.25),
        apply: Rc::new(|_| {}),
    })?;
    s.win.set_value(field_text(1.25).into());
    Ok(s.win.clone_strong())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_clamps_rounds_and_accepts_marks() {
        assert_eq!(parse_speed("1.25"), Some(1.25));
        assert_eq!(parse_speed(" 0.8x "), Some(0.8));
        assert_eq!(parse_speed("１．１×"), Some(1.1));
        assert_eq!(parse_speed("3"), Some(MAX_SPEED));
        assert_eq!(parse_speed("0.1"), Some(MIN_SPEED));
        assert_eq!(parse_speed("1.234"), Some(1.23));
        assert_eq!(parse_speed("快"), None);
        assert_eq!(parse_speed("NaN"), None);
    }

    #[test]
    fn texts_like_qt() {
        assert_eq!(speed_text(1.0), "1×");
        assert_eq!(speed_text(0.5), "0.5×");
        assert_eq!(speed_text(1.25), "1.25×");
        assert_eq!(field_text(1.0), "1.00");
        assert_eq!(field_text(1.5 + STEP), "1.50");
    }
}
