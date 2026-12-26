//! Linux 桌面環境的播放器資訊（MPRIS）：正在播哪一首、播到哪裡，轉成 player-bridge 第 1 版的
//! 訊息，當成一個個播放器外掛連到自己程式的伺服器——仲裁、找歌詞、顯示都不必改。
//!
//! 只讀取，不呼叫任何控制方法（播放、暫停、跳轉）。這個檔是算法，不碰 D-Bus，每個平台都測；收送在 [`dbus`]（只有 Linux）。

#[cfg(target_os = "linux")]
#[path = "mpris_dbus.rs"]
pub mod dbus;

use crate::bridge_client::Snapshot;

/// 播放中多久讀一次位置（毫秒）。
pub const POLL_MS: f64 = 200.0;
/// 暫停、停止時多久看一次：有的播放器這時跳轉不發通知。
const IDLE_MS: f64 = 2_000.0;
/// 一次讀取來回超過這麼久就不採用：系統忙，說不準是哪一刻的位置。
const SLOW_MS: f64 = 50.0;
/// 連續這麼多次都慢就照用（總比沒有好）。
const SLOW_LIMIT: u32 = 5;
/// 每一秒左右才更新一次位置的播放器：快到下一次時密集地看，抓剛換的那一刻。
const CHASE_MS: f64 = 15.0;
/// 提早多少開始看。
const EARLY_MS: f64 = 60.0;
/// 隔超過這麼久才更新的不算（是跳轉）。
const MAX_BEAT_MS: f64 = 5_000.0;
/// 播放中位置這麼久沒有動：當作卡住（緩衝中），掃光停下來等。
const STALL_MS: f64 = 2_500.0;
/// 推算的和播放器說的差這麼多以內，算對得上（通知晚一點到、系統忙）。
const NEAR_MS: f64 = 100.0;
/// 播放器給的字最多留多長（核心另外檢查內容；一行有長度上限，太長會整則被丟掉）。
const MAX_TEXT: usize = 500;

/// 播放器說的狀態。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    Playing,
    Paused,
    #[default]
    Stopped,
}

impl Status {
    /// `PlaybackStatus` 的值；不認得的當作停止。
    #[must_use]
    pub fn of(s: &str) -> Status {
        match s {
            "Playing" => Status::Playing,
            "Paused" => Status::Paused,
            _ => Status::Stopped,
        }
    }
}

/// 一個播放器的屬性（位置另外交，[`Track::position`]）。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Props {
    pub status: Status,
    pub rate: Option<f64>,
    pub track_id: Option<String>,
    pub url: Option<String>,
    pub title: Option<String>,
    pub artists: Vec<String>,
    /// 長度（微秒）
    pub length: Option<i64>,
}

impl Props {
    /// 換曲的判斷：曲目識別碼、網址、曲名其中之一變了。
    fn same_song(&self, other: &Props) -> bool {
        (&self.track_id, &self.url, &self.title) == (&other.track_id, &other.url, &other.title)
    }
}

/// 一個播放器現在播到哪裡。時刻都是單調時鐘的毫秒（[`crate::mono_ms`]）。
#[derive(Debug, Default)]
pub struct Track {
    props: Props,
    /// 位置的基準：（時刻, 毫秒）；播放中照它往後推算
    anchor: Option<(f64, f64)>,
    /// 上一次讀到的：（時刻, 微秒）
    seen: Option<(f64, i64)>,
    /// 位置上一次動的時刻
    moved: Option<f64>,
    /// 隔一段才更新位置的播放器（例：只有整秒）：一段多長（歌裡的毫秒）；每次讀都有動的沒有
    span: Option<f64>,
    /// 看過它一次跳一段（不是猜的）：它說的是那一段的開頭
    coarse: bool,
    /// 知道它剛更新的那一刻（不知道時密集地看，看到換為止）
    timed: bool,
    /// 剛跳轉、剛換曲：它說什麼就是什麼，不看推算的
    jumped: bool,
    slow: u32,
}

impl Track {
    #[must_use]
    pub fn props(&self) -> &Props {
        &self.props
    }

    fn rate(&self) -> f64 {
        self.props.rate.filter(|r| *r > 0.0).unwrap_or(1.0)
    }

    /// 隔多久更新一次位置（照現在的速率換成實際的毫秒）。
    fn beat(&self) -> Option<f64> {
        self.span.map(|s| s / self.rate())
    }

    /// 屬性變了。換曲、狀態或速率變了之後，位置要馬上重讀（回真）。
    pub fn update(&mut self, now: f64, props: Props) -> bool {
        let song = !self.props.same_song(&props);
        let again = song || self.props.status != props.status || self.props.rate != props.rate;
        if song {
            // 新的一首：舊的位置沒有意義；更新的習慣是播放器的，留著
            self.anchor = None;
            self.seeked();
        } else if again {
            // 照舊的速率推算到現在，再照新的往後走
            self.anchor = self.position_at(now).map(|p| (now, p));
            self.seen = None;
            self.moved = Some(now);
            // 停過一陣子：下一次更新的時刻也跟著往後，要重新抓
            self.timed = false;
        }
        self.props = props;
        again
    }

    /// 播放器說它跳轉了（`Seeked`）：位置馬上重讀。
    pub fn seeked(&mut self) {
        self.seen = None;
        self.moved = None;
        self.timed = false;
        self.jumped = true;
    }

    /// 播放器說在 `ms`：隔一段才更新的說的是那一段的開頭，推算的落在同一段裡就照推算的——不然暫停、繼續時會往回跳
    /// 最多一段。
    fn finer(&self, at: f64, ms: f64) -> f64 {
        let end = ms + self.span.unwrap_or(0.0);
        match self.position_at(at) {
            Some(est) if self.coarse && est > ms && est < end + NEAR_MS => est.min(end),
            _ => ms,
        }
    }

    /// 讀到一次位置：`asked`～`answered` 之間，播放器說在 `us` 微秒。
    pub fn position(&mut self, asked: f64, answered: f64, us: i64) {
        if answered - asked > SLOW_MS && self.slow < SLOW_LIMIT {
            self.slow += 1;
            return;
        }
        self.slow = 0;
        let at = f64::midpoint(asked, answered);
        #[allow(clippy::cast_precision_loss)]
        let ms = us.max(0) as f64 / 1_000.0;
        let now = if std::mem::take(&mut self.jumped) {
            ms
        } else {
            self.finer(at, ms)
        };
        let before = self.seen.replace((at, us));
        let Some((then, old)) = before.filter(|_| self.props.status == Status::Playing) else {
            self.anchor = Some((at, now));
            self.moved = Some(at);
            return;
        };
        if old == us {
            // 播放中卻沒有動：隔一段才更新的播放器，照基準往後推算
            self.span.get_or_insert(1_000.0);
            return;
        }
        #[allow(clippy::cast_precision_loss)]
        let span = (us - old) as f64 / 1_000.0;
        let (step, gap) = (span / self.rate(), at - then);
        if step > gap * 1.5 + 50.0 && step <= MAX_BEAT_MS {
            // 一次跳得比時間多：隔一段才更新。剛更新的那一刻在上一次看與這一次看之間
            let moved = f64::midpoint(then, at);
            self.span = Some(span);
            self.coarse = true;
            self.timed = gap <= CHASE_MS * 2.0;
            self.anchor = Some((moved, ms));
            self.moved = Some(moved);
        } else {
            self.span = None;
            self.coarse = false;
            self.timed = false;
            self.anchor = Some((at, ms));
            self.moved = Some(at);
        }
    }

    /// 播放中但位置很久沒有動（緩衝中）。
    fn stalled(&self, now: f64) -> bool {
        self.moved
            .is_some_and(|m| now - m > self.beat().map_or(STALL_MS, |b| STALL_MS.max(b * 2.5)))
    }

    fn running(&self, now: f64) -> bool {
        self.props.status == Status::Playing && !self.stalled(now)
    }

    /// 現在播到哪裡（毫秒）；還沒讀到過時沒有。
    #[must_use]
    pub fn position_at(&self, now: f64) -> Option<f64> {
        let (then, ms) = self.anchor?;
        if self.running(now) {
            Some(ms + (now - then).max(0.0) * self.rate())
        } else if self.props.status == Status::Playing {
            #[allow(clippy::cast_precision_loss)]
            self.seen.map(|(_, us)| us.max(0) as f64 / 1_000.0)
        } else {
            Some(ms)
        }
    }

    /// 下一次該什麼時候讀位置（已經過了＝馬上讀）。
    #[must_use]
    pub fn next(&self) -> f64 {
        let Some((last, _)) = self.seen else {
            return 0.0;
        };
        if self.props.status != Status::Playing {
            return last + IDLE_MS;
        }
        if let (Some(beat), Some(moved)) = (self.beat(), self.moved) {
            let due = moved + beat - EARLY_MS;
            if self.timed && last < due {
                return due;
            }
            // 該動卻沒動：追半拍就好，不要一直密集地問
            if last < moved + beat * 1.5 {
                return last + CHASE_MS;
            }
        }
        last + POLL_MS
    }

    /// 交給 player-bridge 的樣子。
    #[must_use]
    pub fn snapshot(&self, now: f64) -> Snapshot {
        let p = &self.props;
        if p.status == Status::Stopped {
            return Snapshot::default();
        }
        let short = |s: &str| s.chars().take(MAX_TEXT).collect::<String>();
        let artist = p.artists.join("、");
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        Snapshot {
            path: p.url.as_deref().and_then(local_path),
            title: p.title.as_deref().filter(|t| !t.is_empty()).map(short),
            artist: (!artist.is_empty()).then(|| short(&artist)),
            duration_ms: p.length.filter(|l| *l > 0).map(|l| l as u64 / 1_000),
            playing: self.running(now) && self.anchor.is_some(),
            pos_ms: self.position_at(now).unwrap_or(0.0).max(0.0).round() as u64,
            rate: p.rate,
        }
    }
}

/// `file://` 的網址 → 本機路徑。別的網址、別台電腦、解不出來時 None（照演唱者與曲名找歌詞）。
#[must_use]
pub fn local_path(url: &str) -> Option<String> {
    let rest = url.strip_prefix("file://")?;
    let path = &rest[rest.find('/')?..];
    if !matches!(&rest[..rest.len() - path.len()], "" | "localhost") {
        return None;
    }
    let mut out = Vec::with_capacity(path.len());
    let mut bytes = path.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let hex = |b: u8| char::from(b).to_digit(16);
            let (hi, lo) = (hex(bytes.next()?)?, hex(bytes.next()?)?);
            out.push(u8::try_from(hi * 16 + lo).ok()?);
        } else {
            out.push(b);
        }
    }
    String::from_utf8(out)
        .ok()
        .filter(|p| !p.chars().any(char::is_control))
}

/// D-Bus 名稱 `org.mpris.MediaPlayer2.<名稱>[.instance…]` → 來源名稱（英數與 `-`、小寫、最多 32 字）；不是播放器的回 None。
#[must_use]
pub fn player_name(bus: &str) -> Option<String> {
    let name = bus.strip_prefix("org.mpris.MediaPlayer2.")?;
    let name = name.split(".instance").next()?;
    let clean: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .take(32)
        .collect();
    let clean = clean.trim_matches('-');
    // playerctld 只是轉述別的播放器
    (!clean.is_empty() && clean != "playerctld").then(|| clean.to_string())
}

/// 瀏覽器：看影片時也會報告，預設略過。
#[must_use]
pub fn is_browser(name: &str) -> bool {
    const BROWSERS: [&str; 14] = [
        "firefox",
        "librewolf",
        "waterfox",
        "floorp",
        "zen",
        "chromium",
        "chrome",
        "google-chrome",
        "brave",
        "vivaldi",
        "opera",
        "microsoft-edge",
        "epiphany",
        "plasma-browser-integration",
    ];
    BROWSERS
        .iter()
        .any(|b| name == *b || name.strip_prefix(b).is_some_and(|r| r.starts_with('-')))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn song(status: Status, id: &str) -> Props {
        Props {
            status,
            track_id: Some(id.into()),
            title: Some("曲".into()),
            url: Some("file:///home/u/%E6%9B%B2%20%231.flac".into()),
            artists: vec!["甲".into(), "乙".into()],
            length: Some(180_000_000),
            ..Props::default()
        }
    }

    /// 照這個播放器回報位置的方式跑一段：`at(t)`＝時刻 t 的真正位置（毫秒）→ 它說的微秒。回傳每一毫秒推算的最大誤差。
    fn worst(
        t: &mut Track,
        from: f64,
        to: f64,
        real: &dyn Fn(f64) -> f64,
        says: &dyn Fn(f64) -> i64,
    ) -> (f64, u32) {
        let (mut worst, mut reads) = (0.0_f64, 0);
        let mut now = from;
        let mut due = t.next().max(from);
        while now < to {
            if now >= due {
                // 問一次要 1 毫秒
                t.position(now, now + 1.0, says(now + 0.5));
                reads += 1;
                due = t.next().max(now + 1.0);
            }
            if now > from + 2_500.0 {
                worst = worst.max((t.position_at(now).unwrap() - real(now)).abs());
            }
            now += 1.0;
        }
        (worst, reads)
    }

    #[test]
    fn a_player_that_always_knows_its_position() {
        let mut t = Track::default();
        t.update(0.0, song(Status::Playing, "/1"));
        let real = |now: f64| now + 5_000.0;
        #[allow(clippy::cast_possible_truncation)]
        let (e, reads) = worst(&mut t, 0.0, 10_000.0, &real, &|now| {
            (real(now) * 1_000.0) as i64
        });
        assert!(e <= 1.0, "{e}");
        assert!((45..=55).contains(&reads), "一秒 5 次：{reads}");
    }

    /// 只有整秒的播放器：剛換秒的那一刻抓得準，中間照時間推算；不會一直密集地問。
    #[test]
    fn a_player_that_only_counts_seconds() {
        let mut t = Track::default();
        t.update(0.0, song(Status::Playing, "/1"));
        let real = |now: f64| now + 340.0;
        #[allow(clippy::cast_possible_truncation)]
        let (e, reads) = worst(&mut t, 0.0, 20_000.0, &real, &|now| {
            (real(now) / 1_000.0).floor() as i64 * 1_000_000
        });
        assert!(e <= 20.0, "{e}");
        assert!(reads < 260, "20 秒問了 {reads} 次");
    }

    #[test]
    fn pause_seek_rate_and_song_changes() {
        let mut t = Track::default();
        assert!(t.update(0.0, song(Status::Playing, "/1")));
        assert_eq!(t.next(), 0.0, "還沒讀過：馬上讀");
        t.position(0.0, 1.0, 10_000_000);
        assert_eq!(t.position_at(1_000.5), Some(11_000.0));
        // 同一首、沒有變：不必重讀
        assert!(!t.update(1_000.0, song(Status::Playing, "/1")));
        // 半速：從現在的位置接著走
        assert!(t.update(
            1_000.5,
            Props {
                rate: Some(0.5),
                ..song(Status::Playing, "/1")
            }
        ));
        assert_eq!(t.position_at(2_000.5), Some(11_500.0));
        // 暫停：停在讀到的位置
        t.update(
            2_000.5,
            Props {
                rate: Some(0.5),
                ..song(Status::Paused, "/1")
            },
        );
        t.position(2_010.0, 2_011.0, 11_500_000);
        let s = t.snapshot(9_000.0);
        assert_eq!((s.playing, s.pos_ms), (false, 11_500));
        // 跳轉：下一次讀到什麼就是什麼
        t.update(9_000.0, song(Status::Playing, "/1"));
        t.position(9_000.0, 9_001.0, 11_500_000);
        t.seeked();
        assert_eq!(t.next(), 0.0);
        t.position(9_100.0, 9_101.0, 60_000_000);
        assert_eq!(t.snapshot(9_200.5).pos_ms, 60_100);
        // 換曲：讀到新的位置之前不當作在播，免得拿舊的位置找字
        assert!(t.update(9_300.0, song(Status::Playing, "/2")));
        assert!(!t.snapshot(9_310.0).playing);
        t.position(9_320.0, 9_321.0, 0);
        assert!(t.snapshot(9_330.0).playing);
        // 停止：沒有歌
        t.update(9_400.0, song(Status::Stopped, "/2"));
        assert_eq!(t.snapshot(9_410.0), Snapshot::default());
    }

    /// 只有整秒的播放器：暫停、繼續時不往回跳到整秒；跳轉照它說的；換速率之後照樣準。
    #[test]
    fn pausing_a_player_that_only_counts_seconds() {
        #[allow(clippy::cast_possible_truncation)]
        let says = |ms: f64| (ms / 1_000.0).floor() as i64 * 1_000_000;
        let mut t = Track::default();
        t.update(0.0, song(Status::Playing, "/1"));
        let real = |now: f64| now + 340.0;
        worst(&mut t, 0.0, 7_350.0, &real, &|now| says(real(now)));
        // 7.35 秒時暫停（通知晚 8 毫秒到）：歌在 7.69 秒，播放器說 7 秒
        t.update(7_358.0, song(Status::Paused, "/1"));
        t.position(7_358.0, 7_359.0, says(7_690.0));
        let s = t.snapshot(9_000.0);
        assert!(!s.playing && s.pos_ms.abs_diff(7_690) <= 25, "{}", s.pos_ms);
        // 停著時再問也不動；快到下一秒的時候停，也不超過它說的那一秒
        t.position(9_400.0, 9_401.0, says(7_690.0));
        assert!(t.snapshot(9_500.0).pos_ms.abs_diff(7_690) <= 25);
        // 繼續：從停的地方接著走
        t.update(20_000.0, song(Status::Playing, "/1"));
        t.position(20_000.0, 20_001.0, says(7_690.0));
        assert!(t.snapshot(20_100.0).pos_ms.abs_diff(7_790) <= 25);
        let real = |now: f64| now - 20_000.0 + 7_690.0;
        #[allow(clippy::cast_possible_truncation)]
        let (e, _) = worst(&mut t, 20_002.0, 26_000.0, &real, &|now| says(real(now)));
        assert!(e <= 25.0, "{e}");
        // 停著時跳轉（有通知、沒有通知）：照它說的
        t.update(26_000.0, song(Status::Paused, "/1"));
        t.position(26_000.0, 26_001.0, 60_000_000);
        assert_eq!(t.snapshot(26_100.0).pos_ms, 60_000);
        t.seeked();
        t.position(26_200.0, 26_201.0, 59_000_000);
        assert_eq!(t.snapshot(26_300.0).pos_ms, 59_000);
        // 半速：每兩秒才換一次，照樣抓得到
        let half = Props {
            rate: Some(0.5),
            ..song(Status::Playing, "/1")
        };
        t.update(30_000.0, half);
        t.position(30_000.0, 30_001.0, 59_000_000);
        let real = |now: f64| (now - 30_000.0) * 0.5 + 59_000.0;
        #[allow(clippy::cast_possible_truncation)]
        let (e, reads) = worst(&mut t, 30_002.0, 50_000.0, &real, &|now| says(real(now)));
        assert!(e <= 25.0 && reads < 300, "{e}、問了 {reads} 次");
    }

    #[test]
    fn a_stalled_player_waits_and_slow_answers_are_ignored() {
        let mut t = Track::default();
        t.update(0.0, song(Status::Playing, "/1"));
        for k in 0..20 {
            let now = f64::from(k) * 200.0;
            t.position(now, now + 1.0, 3_000_000);
        }
        let s = t.snapshot(3_900.0);
        assert_eq!(
            (s.playing, s.pos_ms),
            (false, 3_000),
            "緩衝中：停在它說的位置"
        );
        t.position(4_000.0, 4_001.0, 3_400_000);
        assert!(t.snapshot(4_010.0).playing, "又動了");
        // 來回太久的不用；一直都慢才照用
        let mut t = Track::default();
        t.update(0.0, song(Status::Playing, "/1"));
        t.position(0.0, 1.0, 0);
        t.position(200.0, 900.0, 900_000);
        assert_eq!(t.position_at(1_000.5), Some(1_000.0));
        for k in 0..6 {
            let now = 1_000.0 + f64::from(k) * 200.0;
            t.position(now, now + 80.0, 9_000_000 + i64::from(k) * 200_000);
        }
        assert!(t.position_at(2_100.0).unwrap() > 9_000.0);
    }

    #[test]
    fn what_goes_to_the_bridge() {
        let mut t = Track::default();
        t.update(0.0, song(Status::Playing, "/1"));
        t.position(0.0, 1.0, 1_234_000);
        let s = t.snapshot(0.5);
        assert_eq!(s.path.as_deref(), Some("/home/u/曲 #1.flac"));
        assert_eq!(s.artist.as_deref(), Some("甲、乙"));
        assert_eq!(
            (s.duration_ms, s.pos_ms, s.playing),
            (Some(180_000), 1_234, true)
        );
        // 沒有曲名、太長的字
        let long = Props {
            title: Some("あ".repeat(2_000)),
            artists: Vec::new(),
            url: Some("https://example.invalid/a.mp3".into()),
            length: Some(-1),
            ..song(Status::Playing, "/2")
        };
        t.update(0.0, long);
        let s = t.snapshot(1.0);
        assert_eq!(s.title.unwrap().chars().count(), MAX_TEXT);
        assert_eq!((s.path, s.artist, s.duration_ms), (None, None, None));
    }

    #[test]
    fn addresses_and_names() {
        assert_eq!(
            local_path("file:///a/b%20c.mp3").as_deref(),
            Some("/a/b c.mp3")
        );
        assert_eq!(
            local_path("file://localhost/a.mp3").as_deref(),
            Some("/a.mp3")
        );
        for bad in [
            "file://nas/a.mp3",
            "file:///a%2",
            "file:///a%zz",
            "file:///a%0Ab",
            "file:///a%FF",
            "http://a/b",
            "file://",
            "/a.mp3",
        ] {
            assert_eq!(local_path(bad), None, "{bad}");
        }
        let n = |s: &str| player_name(&format!("org.mpris.MediaPlayer2.{s}"));
        assert_eq!(n("vlc").as_deref(), Some("vlc"));
        assert_eq!(n("vlc.instance7389").as_deref(), Some("vlc"));
        assert_eq!(n("io.bassi.Amberol").as_deref(), Some("io-bassi-amberol"));
        assert_eq!(n("playerctld"), None);
        assert_eq!(n("..."), None);
        assert_eq!(player_name("org.example.vlc"), None);
        assert!(is_browser("firefox") && is_browser("chromium") && is_browser("firefox-developer"));
        assert!(!is_browser("chrometa") && !is_browser("vlc") && !is_browser("rhythmbox"));
    }
}
