//! Android 的遊戲手把：鍵碼 → 核心的手把按鍵（docs/design/quick-tap.md §3.1）。哪顆做哪件事、長按與重複在核心的
//! [`karastella_core::pad`]，和電腦版同一套。

pub use karastella_core::pad::{Action, Pad, PadInput};

/// Android 的 KeyEvent 鍵碼 → 手把鍵（不是手把的鍵＝None）。扳機與搖桿是類比軸，由接線那一層數位化後用 `Pad` 直接送。
#[must_use]
pub fn from_android_keycode(code: i32) -> Option<Pad> {
    Some(match code {
        96 => Pad::A,      // KEYCODE_BUTTON_A
        97 => Pad::B,      // KEYCODE_BUTTON_B
        99 => Pad::X,      // KEYCODE_BUTTON_X
        100 => Pad::Y,     // KEYCODE_BUTTON_Y
        102 => Pad::Lb,    // KEYCODE_BUTTON_L1
        103 => Pad::Rb,    // KEYCODE_BUTTON_R1
        104 => Pad::Lt,    // KEYCODE_BUTTON_L2
        105 => Pad::Rt,    // KEYCODE_BUTTON_R2
        106 => Pad::Ls,    // KEYCODE_BUTTON_THUMBL
        107 => Pad::Rs,    // KEYCODE_BUTTON_THUMBR
        108 => Pad::Start, // KEYCODE_BUTTON_START
        109 => Pad::Back,  // KEYCODE_BUTTON_SELECT
        19 => Pad::Up,     // KEYCODE_DPAD_UP
        20 => Pad::Down,
        21 => Pad::Left,
        22 => Pad::Right,
        _ => return None,
    })
}

/// 畫面收到的按鍵字 → 手把鍵。Android 打包套上修補過的 Slint 後端時，
/// 遊戲手把的 KEYCODE_BUTTON_* 送成私用區字元 U+E000＋鍵碼；不是這種字（一般按鍵）回 None。
/// 十字鍵照上游對成方向鍵，走一般按鍵的路。
#[must_use]
pub fn pad_of_text(text: &str) -> Option<Pad> {
    let mut it = text.chars();
    let c = it.next()?;
    if it.next().is_some() {
        return None;
    }
    let n = u32::from(c);
    if !(0xE000..=0xE0FF).contains(&n) {
        return None;
    }
    from_android_keycode(i32::try_from(n - 0xE000).ok()?)
}

/// 畫面收到手把鍵的「按下」→ 要做的動作。`repeat`＝系統的自動重複（按住不放）：只有會重複的移動與長按的「結束」用得到。
/// 放開不另外送來，所以按下新的一顆時，前一顆當作已經放開。
pub fn press(input: &mut PadInput, p: Pad, repeat: bool, now_ms: i64) -> Option<Action> {
    if repeat {
        return input.tick(now_ms);
    }
    input.reset();
    input.down(p, now_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn holding_a_button_never_repeats_the_one_before_it() {
        let mut p = PadInput::default();
        assert_eq!(press(&mut p, Pad::Rt, false, 0), Some(Action::SeekForward));
        assert!(press(&mut p, Pad::Rt, true, 1000).is_some(), "按住會重複");
        assert_eq!(press(&mut p, Pad::A, false, 2000), Some(Action::Stamp));
        assert_eq!(press(&mut p, Pad::A, true, 5000), None, "打點按住只算一次");
        assert_eq!(press(&mut p, Pad::Back, false, 6000), None);
        assert_eq!(press(&mut p, Pad::Back, true, 7000), Some(Action::Exit));
        assert_eq!(press(&mut p, Pad::Back, true, 9000), None, "只發一次");
    }

    #[test]
    fn private_use_text_from_the_patched_backend() {
        assert_eq!(
            pad_of_text("\u{E060}"),
            Some(Pad::A),
            "KEYCODE_BUTTON_A＝96"
        );
        assert_eq!(pad_of_text("\u{E066}"), Some(Pad::Lb), "L1＝102");
        assert_eq!(pad_of_text("\u{E067}"), Some(Pad::Rb), "R1＝103");
        assert_eq!(pad_of_text("\u{E06D}"), Some(Pad::Back), "SELECT＝109");
        assert_eq!(pad_of_text("\u{E062}"), None, "BUTTON_C 沒有對應");
        assert_eq!(pad_of_text("a"), None);
        assert_eq!(pad_of_text("\u{E060}x"), None, "只認單獨一個字");
        assert_eq!(pad_of_text(""), None);
        // 長按結束：自動重複的按下當成 tick
        let mut p = PadInput::default();
        assert_eq!(p.down(Pad::Back, 0), None);
        assert_eq!(p.tick(600), None);
        assert_eq!(p.tick(1000), Some(Action::Exit));
    }

    #[test]
    fn android_keycodes() {
        assert_eq!(from_android_keycode(96), Some(Pad::A));
        assert_eq!(from_android_keycode(103), Some(Pad::Rb));
        assert_eq!(from_android_keycode(106), Some(Pad::Ls));
        assert_eq!(from_android_keycode(62), None, "空白鍵是鍵盤，不是手把");
        let mut p = PadInput::default();
        for k in [102, 103, 96] {
            let k = from_android_keycode(k).expect("手把鍵");
            assert_eq!(p.down(k, 0), Some(Action::Stamp), "LB、RB、A 都蓋章");
        }
    }
}
