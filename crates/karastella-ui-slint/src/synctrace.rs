//! 桌面歌詞卡頓的除錯紀錄（環境變數 `KARASTELLA_SYNC_TRACE` 有設才開，平常完全不做事）。
//!
//! 每秒印一行三個數：收到幾則位置、畫面的歌詞時間換了幾次（`changed t`）、實際畫完幾格（繪製通知的 AfterRendering），
//! 各附「最長隔多久」；每次對時另印原因（Follower 的 `Why`）。用來分辨卡住時是哪一段停了：
//! 沒收到位置 → 播放器或線路；收到了但對時停住（Stall／Wait）→ 對時規則；歌詞時間在走、但沒畫 → 繪製排程；
//! 畫了、螢幕卻沒變 → 系統把畫面送上螢幕那一段。時間是 `karastella_shell::mono_ms`（和播放器外掛同一個時鐘）。
//!
//! Windows 上每秒那一行另附同一秒的系統負載（全系統 CPU、桌面歌詞自己的 CPU、磁碟忙碌），第一行先印優先等級
//! （卡頓和 大型編譯、測試在跑的時間重疊；之後桌面歌詞調成高於標準，用來對照有沒有改善）。

use std::cell::RefCell;

use karastella_view::follow::Sync;

/// 一種事件的次數與最長間隔（毫秒）。
#[derive(Default)]
struct Gap {
    n: u32,
    last: Option<f64>,
    max: f64,
}

impl Gap {
    fn hit(&mut self, t: f64) {
        if let Some(l) = self.last {
            self.max = self.max.max(t - l);
        }
        self.last = Some(t);
        self.n += 1;
    }

    /// 這一秒的次數與最長間隔（到現在都還沒來的那一段也算進去），然後歸零。
    fn take(&mut self, now: f64) -> (u32, f64) {
        let tail = self.last.map_or(0.0, |l| now - l);
        let r = (self.n, self.max.max(tail));
        self.n = 0;
        self.max = 0.0;
        r
    }
}

#[derive(Default)]
struct Trace {
    pos: Gap,
    changed: Gap,
    drawn: Gap,
    /// 印過開頭那一行了沒（優先等級）
    told: bool,
    #[cfg(windows)]
    load: karastella_shell::load::LoadMeter,
}

thread_local! {
    static T: RefCell<Option<Trace>> = RefCell::new(
        std::env::var_os("KARASTELLA_SYNC_TRACE").is_some().then(Trace::default),
    );
}

fn with(f: impl FnOnce(&mut Trace)) {
    T.with(|t| {
        if let Some(t) = t.borrow_mut().as_mut() {
            f(t);
        }
    });
}

/// 開著沒。
pub fn on() -> bool {
    T.with(|t| t.borrow().is_some())
}

/// 收到一則位置。
pub fn position(now: f64) {
    with(|t| t.pos.hit(now));
}

/// 畫面的歌詞時間換了（`changed t`；停住時不會來）。
pub fn changed(now: f64) {
    with(|t| t.changed.hit(now));
}

/// 畫完一格。
pub fn drawn(now: f64) {
    with(|t| t.drawn.hit(now));
}

/// 對時（`None`＝Follower 決定不用動，不印）。
pub fn sync(now: f64, s: Option<&Sync>) {
    if let Some(s) = s
        && on()
    {
        println!(
            "追蹤 {now:.0}：對時 {:?} 位置 {:.0} {}",
            s.why,
            s.pos,
            if s.playing { "走" } else { "停" }
        );
    }
}

/// 每秒一行。
pub fn second(now: f64) {
    with(|t| {
        let (pn, pm) = t.pos.take(now);
        let (cn, cm) = t.changed.take(now);
        let (dn, dm) = t.drawn.take(now);
        if !t.told {
            t.told = true;
            #[cfg(windows)]
            println!(
                "追蹤 {now:.0}：優先等級 {}",
                karastella_shell::load::priority_name()
            );
        }
        #[cfg(windows)]
        let load = load_text(t.load.sample());
        #[cfg(not(windows))]
        let load = String::new();
        println!(
            "追蹤 {now:.0}：位置 {pn} 則（最長隔 {pm:.0} ms）、歌詞時間換 {cn} 次（{cm:.0} ms）、畫完 {dn} 格（{dm:.0} ms）{load}"
        );
    });
}

/// 每秒那一行後面接的負載（「｜CPU 全系統 37%、自己 2%、磁碟忙 85%」）。
#[cfg(windows)]
fn load_text(l: Option<karastella_shell::load::Load>) -> String {
    let Some(l) = l else {
        return String::new();
    };
    let disk = l
        .disk
        .map_or_else(|| "磁碟量不到".to_string(), |d| format!("磁碟忙 {d:.0}%"));
    format!("｜CPU 全系統 {:.0}%、自己 {:.1}%、{disk}", l.cpu, l.own)
}

#[cfg(test)]
mod tests {
    use super::Gap;

    #[cfg(windows)]
    #[test]
    fn load_line_reads_naturally() {
        use karastella_shell::load::Load;
        let l = Load {
            cpu: 37.4,
            own: 2.04,
            disk: Some(85.2),
        };
        assert_eq!(
            super::load_text(Some(l)),
            "｜CPU 全系統 37%、自己 2.0%、磁碟忙 85%"
        );
        let l = Load { disk: None, ..l };
        assert_eq!(
            super::load_text(Some(l)),
            "｜CPU 全系統 37%、自己 2.0%、磁碟量不到"
        );
        assert_eq!(super::load_text(None), "");
    }

    #[test]
    fn gap_counts_and_includes_the_silent_tail() {
        let mut g = Gap::default();
        g.hit(0.0);
        g.hit(100.0);
        g.hit(150.0);
        assert_eq!(g.take(1000.0), (3, 850.0));
        // 下一秒什麼都沒來：最長間隔是從最後一次到現在
        assert_eq!(g.take(2000.0), (0, 1850.0));
        g.hit(2100.0);
        assert_eq!(g.take(2200.0), (1, 1950.0));
    }
}
