//! 遊戲手把打點（docs/design/quick-tap.md §3）：讀手把在平台層（`karastella-shell` 的 `gamepad`），哪顆做哪件事、長按與重複
//! 在核心的 `pad`；這裡把兩邊接起來，要做的動作連同**按下的時刻**排進佇列，畫面端被事件喚醒後取走。
//!
//! 按下的時刻以整數交給 Python（這個行程自己的起點，只拿來交回 `Session.tap_stamp(at=…)`），蓋章照那一刻聽到的位置算，
//! 畫面晚一點才處理也不影響。
//!
//! 目前只有 Windows 讀得到手把；其他平台的 `Gamepad` 建得起來、沒有任何事件。

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use karastella_core::pad::{Action, Pad, PadMap, PadQueue, Shown, Todo, What};
use pyo3::prelude::*;
use pyo3::types::PyDict;

/// 時刻的起點。
fn base() -> Instant {
    static BASE: OnceLock<Instant> = OnceLock::new();
    *BASE.get_or_init(Instant::now)
}

/// 時刻 → 交給 Python 的整數（奈秒）。
fn token_of(at: Instant) -> u64 {
    let d = at.checked_duration_since(base()).unwrap_or_default();
    u64::try_from(d.as_nanos()).unwrap_or(u64::MAX)
}

/// [`token_of`] 的反向。
pub fn instant_of(token: u64) -> Instant {
    base()
        .checked_add(Duration::from_nanos(token))
        .unwrap_or_else(Instant::now)
}

/// 交給 Python 的一件事：（種類, 內容, 按下的時刻, 手把的編號）。種類是 "action"（內容＝動作）、"button"（錄製中；內容＝按鍵）、
/// "connected"（內容＝手把的名稱）、"gone"。
type Item = (&'static str, String, u64, String);

fn item(t: Todo) -> Item {
    let (kind, value) = match t.what {
        What::Act(a) => ("action", a.id().to_string()),
        What::Button(p) => ("button", p.id().to_string()),
        What::Connected(name) => ("connected", name),
        What::Gone => ("gone", String::new()),
    };
    (kind, value, token_of(t.at), t.pad)
}

/// 平台層回報的一件事交給佇列；有新的事時回 true（要喚醒畫面）。
#[cfg(windows)]
fn feed(q: &mut PadQueue, s: karastella_shell::gamepad::Signal) -> bool {
    use karastella_shell::gamepad::Signal;
    match s {
        Signal::Button {
            slot,
            name,
            down,
            at,
        } => q.button(slot, name, down, at),
        Signal::Tick(at) => q.tick(at),
        Signal::Lost => {
            q.lost();
            false
        }
        Signal::Connected(i) => q.connected(i.slot, i.id, i.name),
        Signal::Gone(slot) => q.gone(slot),
    }
}

fn lock(m: &Mutex<PadQueue>) -> MutexGuard<'_, PadQueue> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// 設定檔的 `tap.gamepad_keys`（動作 → 按鍵的清單；只有改過的）→ 對應表。
fn map_of(changes: Option<BTreeMap<String, Vec<String>>>) -> PadMap {
    let changes = changes.unwrap_or_default();
    PadMap::with_changes(changes.iter().map(|(a, k)| (a.as_str(), k.clone())))
}

/// 遊戲手把。`changes`：和預設不同的按鍵（設定檔的 `tap.gamepad_keys`）。建好先停著，`set_active(True)` 才開始讀。
#[pyclass(module = "karastella", frozen)]
pub struct Gamepad {
    inner: Arc<Mutex<PadQueue>>,
    #[cfg(windows)]
    wake: Option<Arc<karastella_shell::event::OsEvent>>,
    #[cfg(windows)]
    pads: Mutex<Option<karastella_shell::gamepad::Gamepads>>,
    #[cfg(all(windows, feature = "testing"))]
    fake: Option<karastella_shell::gamepad::Fake>,
}

#[pymethods]
impl Gamepad {
    /// `fake`：不讀真的手把，由 `press` 按（只有測試用的建置有；發行版給 True 會丟 ValueError）。
    #[new]
    #[pyo3(signature = (changes=None, fake=false))]
    pub fn new(changes: Option<BTreeMap<String, Vec<String>>>, fake: bool) -> PyResult<Self> {
        // 時刻的起點先定下來：之後按下的時刻都在它後面
        let _ = base();
        let inner = Arc::new(Mutex::new(PadQueue::new(map_of(changes))));
        if fake && !cfg!(all(windows, feature = "testing")) {
            return Err(pyo3::exceptions::PyValueError::new_err(
                "the fake gamepad is only in testing builds",
            ));
        }
        #[cfg(windows)]
        {
            use karastella_shell::gamepad::Gamepads;
            let wake = karastella_shell::event::OsEvent::new().ok().map(Arc::new);
            let (i, w) = (Arc::clone(&inner), wake.clone());
            let on = move |s| {
                let more = feed(&mut lock(&i), s);
                if more && let Some(w) = &w {
                    w.set();
                }
            };
            #[cfg(feature = "testing")]
            let (pads, fake) = if fake {
                let f = karastella_shell::gamepad::Fake::default();
                (Gamepads::start_with(Box::new(f.clone()), on), Some(f))
            } else {
                (Gamepads::start(on), None)
            };
            #[cfg(not(feature = "testing"))]
            let pads = Gamepads::start(on);
            Ok(Gamepad {
                inner,
                wake,
                pads: Mutex::new(pads),
                #[cfg(feature = "testing")]
                fake,
            })
        }
        #[cfg(not(windows))]
        Ok(Gamepad { inner })
    }

    /// 給 `QWinEventNotifier` 的事件句柄（有事可以取時被設起來）；這個平台沒有時 None。
    #[getter]
    pub fn event_handle(&self) -> Option<isize> {
        #[cfg(windows)]
        {
            self.wake.as_ref().map(|w| w.handle())
        }
        #[cfg(not(windows))]
        {
            None
        }
    }

    /// 要不要讀手把：打點模式開著、手把按鍵的設定畫面開著時才讀。
    pub fn set_active(&self, on: bool) {
        if on {
            // 接著的手把會重新報一次
            lock(&self.inner).restart();
        }
        #[cfg(windows)]
        if let Ok(g) = self.pads.lock()
            && let Some(p) = g.as_ref()
        {
            p.set_active(on);
        }
        if !on {
            lock(&self.inner).take();
        }
    }

    /// 接著的手把：[(編號, 名稱)]，照第幾支的順序；同型號的兩支編號相同。只有正在讀的時候才知道。
    pub fn pads(&self) -> Vec<(String, String)> {
        lock(&self.inner).pads()
    }

    /// 錄製按鍵：開著時只回報按了哪一顆（"button"），不做動作。
    pub fn set_capture(&self, on: bool) {
        lock(&self.inner).set_capture(on);
    }

    /// 換對應（設定改了）。
    #[pyo3(signature = (changes=None))]
    pub fn set_map(&self, changes: Option<BTreeMap<String, Vec<String>>>) {
        lock(&self.inner).set_map(map_of(changes));
    }

    /// 取出排著的事（依序）：[(種類, 內容, 按下的時刻, 手把的編號)]。
    pub fn take(&self) -> Vec<Item> {
        lock(&self.inner).take().into_iter().map(item).collect()
    }

    /// 放掉執行緒（程式結束前；之後的呼叫都沒有作用）。
    pub fn close(&self, py: Python<'_>) {
        #[cfg(windows)]
        {
            let p = self.pads.lock().ok().and_then(|mut g| g.take());
            py.detach(|| drop(p));
        }
        #[cfg(not(windows))]
        let _ = py;
    }

    /// 假的手把：按下、放開、拔掉（`name` 給 None）、換到別的程式（"away"、"back"）。認不得的名稱回 False。
    #[cfg(all(windows, feature = "testing"))]
    #[pyo3(signature = (name, down=true, slot=0))]
    pub fn press(&self, name: Option<&str>, down: bool, slot: usize) -> bool {
        let Some(f) = &self.fake else { return false };
        match name {
            None => f.set(slot, None),
            Some("away") => f.set_away(true),
            Some("back") => f.set_away(false),
            Some(n) => return f.press(slot, n, down),
        }
        true
    }

    /// 現在接著哪幾支：[(編號, 名稱)]；編號、名稱問不到時是空字串。
    #[staticmethod]
    pub fn connected(py: Python<'_>) -> Vec<(String, String)> {
        #[cfg(windows)]
        {
            py.detach(karastella_shell::gamepad::Gamepads::connected)
                .into_iter()
                .map(|p| (p.id, p.name))
                .collect()
        }
        #[cfg(not(windows))]
        {
            let _ = py;
            Vec::new()
        }
    }
}

/// 一顆按鍵怎麼寫給人看：（種類, 字）。種類是 "printed"（照印字）、"dpad"（十字鍵的方向）、"left"、"right"（搖桿的方向）、
/// "left_click"、"right_click"（按下搖桿；字是空的）。
fn shown(p: Pad) -> (&'static str, &'static str) {
    match p.shown() {
        Shown::Printed(s) => ("printed", s),
        Shown::Dpad(s) => ("dpad", s),
        Shown::LeftStick(s) => ("left", s),
        Shown::RightStick(s) => ("right", s),
        Shown::LeftClick => ("left_click", ""),
        Shown::RightClick => ("right_click", ""),
    }
}

/// 全部的按鍵：[(按鍵, 種類, 字)]（種類與字同 `gamepad_map`）。
#[pyfunction]
pub fn gamepad_buttons() -> Vec<(&'static str, &'static str, &'static str)> {
    Pad::ALL
        .into_iter()
        .map(|p| {
            let (kind, text) = shown(p);
            (p.id(), kind, text)
        })
        .collect()
}

/// 對應表給畫面看的樣子：{動作: [(按鍵, 種類, 字)]}，照對話框的順序；空的清單＝不指派。
#[pyfunction]
#[pyo3(signature = (changes=None))]
pub fn gamepad_map(
    py: Python<'_>,
    changes: Option<BTreeMap<String, Vec<String>>>,
) -> PyResult<Bound<'_, PyDict>> {
    let m = map_of(changes);
    let d = PyDict::new(py);
    for a in Action::ALL {
        let keys: Vec<(&str, &str, &str)> = m
            .keys(a)
            .iter()
            .map(|p| {
                let (kind, text) = shown(*p);
                (p.id(), kind, text)
            })
            .collect();
        d.set_item(a.id(), keys)?;
    }
    Ok(d)
}

/// 改好的對應（{動作: [按鍵]}，全部的動作都給）→（和預設不同的〔存進設定檔的〕, 衝突 {按鍵: [動作]}）。
#[pyfunction]
#[allow(clippy::type_complexity)]
pub fn gamepad_changes(
    map: BTreeMap<String, Vec<String>>,
) -> (BTreeMap<String, Vec<String>>, BTreeMap<String, Vec<String>>) {
    let mut m = PadMap::default();
    for (a, keys) in &map {
        if let Some(a) = Action::from_id(a) {
            m.set(a, keys.iter().filter_map(|k| Pad::from_id(k)));
        }
    }
    let changes = m
        .changes()
        .into_iter()
        .map(|(a, k)| {
            (
                a.id().to_string(),
                k.iter().map(|p| p.id().to_string()).collect(),
            )
        })
        .collect();
    let conflicts = m
        .conflicts()
        .into_iter()
        .map(|(p, who)| {
            (
                p.id().to_string(),
                who.iter().map(|a| a.id().to_string()).collect(),
            )
        })
        .collect();
    (changes, conflicts)
}
