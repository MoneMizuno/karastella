//! 主視窗拿著的全域設定：選項按了「確定」、換了工作目錄、別的程式說設定改了之後換成新的一份，不必重開。
//!
//! 主視窗裡幾十個地方各拿一份參照、用到時才讀，換的那一刻可能正有人借著舊的那一份。所以換的時候舊的不動，新的接在後面，
//! 之後一律讀最後一份；舊的留到主視窗關掉——一份只有幾 KB，改幾次設定才多幾份。

use std::cell::OnceCell;

use karastella_core::settings::Layer;

/// 會換新的設定層。
#[derive(Debug, Default)]
pub struct LiveLayer {
    value: Option<Layer>,
    next: OnceCell<Box<LiveLayer>>,
}

impl LiveLayer {
    #[must_use]
    pub fn new(value: Option<Layer>) -> LiveLayer {
        LiveLayer {
            value,
            next: OnceCell::new(),
        }
    }

    fn last(&self) -> &LiveLayer {
        let mut at = self;
        while let Some(n) = at.next.get() {
            at = n;
        }
        at
    }

    /// 目前的設定；沒有設定資料夾時 None。
    #[must_use]
    pub fn get(&self) -> Option<&Layer> {
        self.last().value.as_ref()
    }

    /// 換成新的一份：之後的 [`Self::get`] 都是它，先前拿到的參照照樣有效。
    pub fn set(&self, value: Option<Layer>) {
        // 最後一份後面一定還沒有接東西，接得上
        let _ = self.last().next.set(Box::new(LiveLayer::new(value)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use karastella_core::settings::{Value, parse_global};

    #[test]
    fn the_newest_layer_is_read_and_old_references_stay() {
        let layer = |n: u32| {
            Some(parse_global(format!("[general]\nautosave_minutes = {n}\n").as_bytes()).layer)
        };
        let minutes = |l: &LiveLayer| {
            l.get()
                .and_then(|l| l.get(&["general", "autosave_minutes"]).cloned())
        };
        let live = LiveLayer::new(layer(3));
        let old = live.get().expect("第一份");
        assert_eq!(minutes(&live), Some(Value::Int(3)));
        live.set(layer(7));
        live.set(layer(9));
        assert_eq!(minutes(&live), Some(Value::Int(9)), "讀最後一份");
        assert_eq!(
            old.get(&["general", "autosave_minutes"]),
            Some(&Value::Int(3)),
            "換之前拿到的照樣是原本的"
        );
        live.set(None);
        assert_eq!(minutes(&live), None);
        assert_eq!(minutes(&LiveLayer::default()), None);
    }
}
