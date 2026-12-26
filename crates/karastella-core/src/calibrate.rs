//! 延遲校正的計算（tap-flow §4.3）：滴答聲與按鍵配對，算出校正量與抖動，判斷能不能套用。
//!
//! 純計算：滴答聲的位置與按鍵的 `stamp()` 值（不套校正）由呼叫端給，所以可以用合成的按鍵資料測（tap-flow §8）。
//!
//! - **收鍵窗**：每一下滴答聲前 150 ms 到後 650 ms（間隔 800 ms 時相鄰的窗剛好接上）。窗內第一下按鍵配給這一下，
//!   同一個窗內多按的不計（多按），窗內沒按算漏按。預備拍也開窗，只用來判斷、不計入結果。
//! - **誤差**＝按鍵的值 − 滴答聲的位置（正值＝按得比聲音晚）；**校正量**＝−中位數（通常是負值）；**抖動**＝MAD。
//! - **可能超出量測範圍**（延遲超過 650 ms 的按鍵會被配到下一下、看起來像提早）：三個跡象——最後一下之後還有多出來的
//!   按鍵、第一下沒有按鍵而之後每下都有、中位數落在收鍵窗前緣 30 ms 或後緣 50 ms 以內——至少兩個成立就不給套用，
//!   只有一個時警示。「第一下」的起算：預備拍期間有按鍵就從第一下預備拍算起，沒有就從第一下計數的滴答聲算起。
//! - 門檻（16 次、20 ms、收鍵窗）隨 SP1、SP2 的量測定案（tap-flow §4.3）；有效次數的下限與多按的上限是暫定。

/// 量測的設定。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
    /// 收鍵窗：滴答聲前幾毫秒
    pub before_ms: f64,
    /// 收鍵窗：滴答聲後幾毫秒
    pub after_ms: f64,
    /// 最後一下之後再收多久（不配對，只用來判斷）
    pub tail_ms: f64,
    /// 有效次數至少幾次（暫定：計數的 16 下裡 12 下）
    pub min_valid: usize,
    /// 多按最多幾下（暫定）
    pub max_extra: usize,
    /// 抖動超過這個值時建議重測
    pub jitter_warn_ms: f64,
}

impl Default for Plan {
    fn default() -> Plan {
        Plan {
            before_ms: 150.0,
            after_ms: 650.0,
            tail_ms: 1500.0,
            min_valid: 12,
            max_extra: 4,
            jitter_warn_ms: 20.0,
        }
    }
}

/// 判定。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// 可以套用
    Ok,
    /// 可以套用，但抖動偏大（建議重測或改用有線裝置）
    Jittery,
    /// 有效次數不足或多按太多：只能重測
    TooFew,
    /// 可能超出量測範圍（延遲可能超過 650 ms）：只能重測
    OutOfRange,
}

/// 結果。
#[derive(Clone, Debug, PartialEq)]
pub struct Outcome {
    pub verdict: Verdict,
    /// 校正量（毫秒；−中位數）。有效次數為 0 時是 0。
    pub offset_ms: f64,
    /// 抖動（MAD，毫秒）
    pub jitter_ms: f64,
    /// 計數的那幾下裡配到按鍵的次數
    pub valid: usize,
    pub missed: usize,
    /// 同一個窗內多按的（含預備拍的窗）
    pub extra: usize,
    /// 「可能超出量測範圍」成立的跡象數（0～3）；1 個時警示
    pub range_signs: u8,
}

impl Outcome {
    pub fn can_apply(&self) -> bool {
        matches!(self.verdict, Verdict::Ok | Verdict::Jittery)
    }
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(f64::total_cmp);
    let n = v.len();
    if n == 0 {
        return 0.0;
    }
    if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    }
}

/// 算結果。`clicks`：每一下滴答聲的位置（毫秒，照順序；前 `count_in` 下是預備拍）；`taps`：每一下按鍵的值。
pub fn analyze(clicks: &[f64], count_in: usize, taps: &[f64], plan: &Plan) -> Outcome {
    let mut taps: Vec<f64> = taps.iter().copied().filter(|t| t.is_finite()).collect();
    taps.sort_by(f64::total_cmp);
    let count_in = count_in.min(clicks.len());
    let mut paired: Vec<Option<f64>> = vec![None; clicks.len()];
    let mut extra = 0usize;
    for &t in &taps {
        // 收鍵窗前後相接；落在兩個窗的接縫時歸後面那一下
        let hit = clicks
            .iter()
            .rposition(|&c| t >= c - plan.before_ms && t < c + plan.after_ms);
        if let Some(i) = hit {
            if paired[i].is_none() {
                paired[i] = Some(t - clicks[i]);
            } else {
                extra += 1;
            }
        }
    }
    let counted = &paired[count_in..];
    let mut errs: Vec<f64> = counted.iter().flatten().copied().collect();
    let valid = errs.len();
    let missed = counted.len() - valid;
    let med = median(&mut errs);
    let mut dev: Vec<f64> = errs.iter().map(|e| (e - med).abs()).collect();
    let jitter = median(&mut dev);
    // 跡象一：最後一下的窗之後（到收尾之前）還有按鍵
    let last = clicks.last().copied().unwrap_or(0.0);
    let tail = taps
        .iter()
        .any(|&t| t >= last + plan.after_ms && t < last + plan.after_ms + plan.tail_ms);
    // 跡象二：第一下沒有按鍵而之後每下都有（預備拍有按就從預備拍算起）
    let from = if paired[..count_in].iter().any(Option::is_some) {
        0
    } else {
        count_in
    };
    let rest = &paired[from..];
    let first_missing =
        rest.len() >= 2 && rest[0].is_none() && rest[1..].iter().all(Option::is_some);
    // 跡象三：中位數貼近收鍵窗的邊緣
    let edge = valid > 0 && (med <= -plan.before_ms + 30.0 || med >= plan.after_ms - 50.0);
    let range_signs = u8::from(tail) + u8::from(first_missing) + u8::from(edge);
    let verdict = if range_signs >= 2 {
        Verdict::OutOfRange
    } else if valid < plan.min_valid || extra > plan.max_extra {
        Verdict::TooFew
    } else if jitter > plan.jitter_warn_ms {
        Verdict::Jittery
    } else {
        Verdict::Ok
    };
    Outcome {
        verdict,
        offset_ms: if valid > 0 { -med } else { 0.0 },
        jitter_ms: jitter,
        valid,
        missed,
        extra,
        range_signs,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const INTERVAL: f64 = 800.0;

    /// 4 下預備拍＋16 下，第一下在 1 秒。
    fn clicks() -> Vec<f64> {
        (0..20).map(|i| 1000.0 + f64::from(i) * INTERVAL).collect()
    }

    /// 每一下都在 `delay` 之後按（加一點可重現的抖動）；`from` 起才按。
    fn taps(delay: f64, from: usize, upto: usize) -> Vec<f64> {
        clicks()[from..upto]
            .iter()
            .enumerate()
            .map(|(k, c)| c + delay + [-4.0, 3.0, -1.0, 5.0, 0.0, -3.0][k % 6])
            .collect()
    }

    #[test]
    fn a_steady_player_gets_the_negated_median() {
        let o = analyze(&clicks(), 4, &taps(42.0, 4, 20), &Plan::default());
        assert_eq!(o.verdict, Verdict::Ok);
        assert!((o.offset_ms + 42.0).abs() < 1.0, "{o:?}");
        assert!(o.jitter_ms < 5.0 && o.valid == 16 && o.missed == 0 && o.extra == 0);
        // 預備拍跟著按也不計入
        let o = analyze(&clicks(), 4, &taps(42.0, 0, 20), &Plan::default());
        assert_eq!((o.verdict, o.valid), (Verdict::Ok, 16));
    }

    #[test]
    fn one_extra_tap_or_a_late_start_still_applies() {
        // 只多按一下（拍子停了還多按）
        let mut t = taps(60.0, 4, 20);
        t.push(clicks()[19] + 1200.0);
        let o = analyze(&clicks(), 4, &t, &Plan::default());
        assert_eq!(o.range_signs, 1);
        assert!(o.can_apply(), "{o:?}");
        // 第一下漏按（慢了才開始按）
        let o = analyze(&clicks(), 4, &taps(60.0, 5, 20), &Plan::default());
        assert_eq!((o.range_signs, o.missed), (1, 1));
        assert!(o.can_apply(), "{o:?}");
    }

    #[test]
    fn seven_hundred_ms_is_blocked_with_or_without_count_in_taps() {
        // 延遲 700 ms：每一下都被配到下一下的窗（看起來提早 100 ms）、第一個計數窗沒按鍵、最後一下之後多一下
        let o = analyze(&clicks(), 4, &taps(700.0, 4, 20), &Plan::default());
        assert_eq!(o.verdict, Verdict::OutOfRange, "{o:?}");
        // 預備拍也跟著按：預備拍最後一下的按鍵掉進第一個計數窗，所以從第一下預備拍算起
        let o = analyze(&clicks(), 4, &taps(700.0, 0, 20), &Plan::default());
        assert_eq!(o.verdict, Verdict::OutOfRange, "{o:?}");
        assert!(!o.can_apply());
    }

    #[test]
    fn too_few_or_too_many_taps_cannot_apply() {
        let o = analyze(&clicks(), 4, &taps(30.0, 4, 12), &Plan::default());
        assert_eq!(o.verdict, Verdict::TooFew);
        let mut t = taps(30.0, 4, 20);
        for c in &clicks()[4..12] {
            t.push(c + 200.0);
        }
        let o = analyze(&clicks(), 4, &t, &Plan::default());
        assert_eq!((o.verdict, o.extra), (Verdict::TooFew, 8));
        let o = analyze(&clicks(), 4, &[], &Plan::default());
        assert_eq!((o.verdict, o.offset_ms), (Verdict::TooFew, 0.0));
    }

    #[test]
    fn large_jitter_warns_but_applies() {
        let t: Vec<f64> = clicks()[4..]
            .iter()
            .enumerate()
            .map(|(k, c)| c + 50.0 + if k % 2 == 0 { -40.0 } else { 40.0 })
            .collect();
        let o = analyze(&clicks(), 4, &t, &Plan::default());
        assert_eq!(o.verdict, Verdict::Jittery);
        assert!(o.can_apply());
    }
}
