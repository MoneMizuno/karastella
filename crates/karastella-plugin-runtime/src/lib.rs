//! 格式外掛的執行環境（Wasm 外掛；extension-and-abi §2，確認）。
//!
//! 安全的根據是「外掛沒有任何權限」：
//! - 外掛是 WebAssembly 模組，由 Wasmtime 執行。**模組只要有任何匯入就拒載**——不給 WASI、
//!   不給任何主程式的函式，所以外掛不能開檔、連網、啟動行程、讀時間或環境變數。
//! - 外掛只能存取自己的線性記憶體（有界限檢查），拿不到主程式的記憶體。
//! - 每次呼叫都用新的 `Store` 與實例：呼叫之間不留狀態，結果只由輸入決定。
//! - 上限：計算量（fuel，和機器快慢無關）、30 秒的牆鐘保險（epoch）、記憶體（`ResourceLimiter`）、
//!   呼叫堆疊、輸出大小。超過就停下，只有這一次呼叫失敗，主程式照常；執行環境本身 panic 也攔下來。
//! - 斷路器：同一個外掛連續 3 次 `crashed` 或 `timeout` 就暫停（§2.6）。
//!
//! 外掛的匯出（extension-and-abi §2.3）：
//! - `memory`
//! - `koto_api_version -> i32`
//! - `koto_alloc(len: i32) -> i32`：主程式放輸入用
//! - `koto_sniff(fmt, fmt_len, head, head_len, ext, ext_len) -> i32`：0～1000
//! - `koto_read(fmt, fmt_len, data, data_len, input, input_len) -> i32`：0＝成功、1＝錯誤
//! - `koto_write(fmt, fmt_len, input, input_len) -> i32`：同上
//! - `koto_output_ptr -> i32`、`koto_output_len -> i32`：最近一次 read／write 的輸出

pub mod registry;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use wasmtime::{
    Config, Engine, Extern, Instance, Memory, Module, ResourceLimiter, Store, Trap, TypedFunc,
};

/// 外掛介面的版本。
pub const API_VERSION: i32 = 1;

/// 斷路器：連續幾次 `crashed` 或 `timeout` 就暫停（§2.6）。
pub const STRIKES: u32 = 3;

/// 牆鐘保險切成幾格：每格推進一次 epoch，所以實際的上限在設定值與多一格之間。
const TICKS: u32 = 30;

/// 呼叫的上限（extension-and-abi §2.6）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// 讀、寫每次呼叫可用的計算量（Wasmtime 的 fuel；`[plugins] call_budget`）。
    pub fuel: u64,
    /// sniff 每次呼叫可用的計算量（`[plugins] sniff_budget`）。
    pub sniff_fuel: u64,
    /// 每次呼叫的牆鐘時間保險（固定 30 秒；只防計算量量不到的情況）。
    pub wall_clock: Duration,
    /// 外掛線性記憶體的上限（位元組；`[plugins] memory_limit_mb`）。
    pub memory_bytes: usize,
    /// `read_output` 的上限（位元組）。
    pub output_bytes: usize,
    /// `write_output` 的上限（位元組）。
    pub write_output_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            fuel: 2_000_000_000,
            sniff_fuel: 50_000_000,
            wall_clock: Duration::from_secs(30),
            memory_bytes: 256 * 1024 * 1024,
            output_bytes: 256 * 1024 * 1024,
            write_output_bytes: 64 * 1024 * 1024,
        }
    }
}

/// 拒載的原因（`plugin.load_failed` 的 `reason`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadError {
    /// 不是合法的 Wasm 模組。
    Invalid(String),
    /// 模組有匯入：外掛不能要任何權限。
    Imports(Vec<String>),
    /// 少了必要的匯出，或型別不對。
    Exports(String),
    /// 外掛介面的版本不符。
    ApiVersion(i32),
}

/// 一次呼叫失敗的原因（`plugin.read_failed`／`write.plugin_failed` 的 `reason`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallError {
    /// 外掛自己回了錯誤；附上它的說明（只放在詳細資訊，不當指令）。
    Error(String),
    /// 外掛執行出錯（例：存取越界、`unreachable`）。
    Crashed(String),
    /// 用完計算量，或超過牆鐘保險。
    Timeout,
    /// 要的記憶體超過上限。
    OutOfMemory,
    /// 輸出的位置或大小不合理（sniff 的分數不在 0～1000 也算）。
    BadOutput(String),
    /// 斷路器已暫停這個外掛：這次沒有呼叫它。
    Suspended,
}

/// 外掛執行環境：一個 Wasmtime 引擎，加上推進 epoch 的計時執行緒（牆鐘保險）。
pub struct Runtime {
    engine: Engine,
    limits: Limits,
    _ticker: Ticker,
}

/// 編譯好、驗證過的外掛模組，以及它在這次執行中的狀態（斷路器、sniff 失敗記過沒）。
pub struct Plugin {
    module: Module,
    strikes: AtomicU32,
    suspended: AtomicBool,
    suspended_notice: AtomicBool,
    sniff_noted: AtomicBool,
}

impl Plugin {
    fn new(module: Module) -> Plugin {
        Plugin {
            module,
            strikes: AtomicU32::new(0),
            suspended: AtomicBool::new(false),
            suspended_notice: AtomicBool::new(false),
            sniff_noted: AtomicBool::new(false),
        }
    }

    /// 斷路器是否已暫停這個外掛。
    pub fn is_suspended(&self) -> bool {
        self.suspended.load(Ordering::SeqCst)
    }

    /// 剛被暫停、還沒通知過時回 true（只回一次）：呼叫端據此記 `plugin.suspended`。
    pub fn take_suspended_notice(&self) -> bool {
        self.suspended_notice.swap(false, Ordering::SeqCst)
    }

    /// 「重試」：解除暫停，重新計數。
    pub fn resume(&self) {
        self.strikes.store(0, Ordering::SeqCst);
        self.suspended.store(false, Ordering::SeqCst);
        self.suspended_notice.store(false, Ordering::SeqCst);
    }

    /// sniff 失敗時呼叫：這次執行第一次失敗回 true（`plugin.sniff_failed` 每個外掛只記一次）。
    pub fn first_sniff_failure(&self) -> bool {
        !self.sniff_noted.swap(true, Ordering::SeqCst)
    }
}

/// 推進 epoch 的執行緒；`Runtime` 結束時停下並等它結束。
struct Ticker {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Ticker {
    fn start(engine: Engine, interval: Duration) -> Result<Ticker, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let thread = std::thread::Builder::new()
            .name("karastella-plugin-epoch".into())
            .spawn(move || {
                // 照固定的節拍推進；park_timeout 可能提早醒來，所以看時間而不是醒來的次數
                let mut next = Instant::now() + interval;
                while !flag.load(Ordering::SeqCst) {
                    let now = Instant::now();
                    if now >= next {
                        engine.increment_epoch();
                        next += interval;
                    } else {
                        std::thread::park_timeout(next - now);
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Ticker {
            stop,
            thread: Some(thread),
        })
    }
}

impl Drop for Ticker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            t.thread().unpark();
            let _ = t.join();
        }
    }
}

struct Guard {
    max_memory: usize,
    hit_memory: bool,
}

impl ResourceLimiter for Guard {
    fn memory_growing(
        &mut self,
        _current: usize,
        desired: usize,
        _maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        if desired > self.max_memory {
            self.hit_memory = true;
            return Ok(false);
        }
        Ok(true)
    }

    fn table_growing(
        &mut self,
        _current: usize,
        desired: usize,
        _maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        Ok(desired <= 100_000)
    }

    fn instances(&self) -> usize {
        1
    }
    fn tables(&self) -> usize {
        4
    }
    fn memories(&self) -> usize {
        1
    }
}

const EXPORTS: &[(&str, usize, usize)] = &[
    ("koto_api_version", 0, 1),
    ("koto_alloc", 1, 1),
    ("koto_sniff", 6, 1),
    ("koto_read", 6, 1),
    ("koto_write", 4, 1),
    ("koto_output_ptr", 0, 1),
    ("koto_output_len", 0, 1),
];

impl Runtime {
    pub fn new(limits: Limits) -> Result<Runtime, String> {
        let mut config = Config::new();
        config.consume_fuel(true);
        config.epoch_interruption(true);
        // 呼叫堆疊的上限：無窮遞迴會停下來，不會拖垮主程式
        config.max_wasm_stack(1024 * 1024);
        let engine = Engine::new(&config).map_err(|e| e.to_string())?;
        let interval = (limits.wall_clock / TICKS).max(Duration::from_millis(1));
        let ticker = Ticker::start(engine.clone(), interval)?;
        Ok(Runtime {
            engine,
            limits,
            _ticker: ticker,
        })
    }

    /// 編譯並檢查外掛：不能有任何匯入；要有全部的匯出；介面版本要相同。
    pub fn load(&self, wasm: &[u8]) -> Result<Plugin, LoadError> {
        match catch_unwind(AssertUnwindSafe(|| self.load_inner(wasm))) {
            Ok(r) => r,
            Err(_) => Err(LoadError::Invalid("the plugin runtime panicked".into())),
        }
    }

    fn load_inner(&self, wasm: &[u8]) -> Result<Plugin, LoadError> {
        // 只收二進位的模組：文字格式（WAT）不編譯
        let module = Module::from_binary(&self.engine, wasm)
            .map_err(|e| LoadError::Invalid(e.to_string()))?;
        let imports: Vec<String> = module
            .imports()
            .map(|i| format!("{}::{}", i.module(), i.name()))
            .collect();
        if !imports.is_empty() {
            return Err(LoadError::Imports(imports));
        }
        let has_memory = module
            .exports()
            .any(|e| e.name() == "memory" && e.ty().memory().is_some());
        if !has_memory {
            return Err(LoadError::Exports("memory".into()));
        }
        for (name, params, results) in EXPORTS {
            let ok = module.exports().any(|e| {
                e.name() == *name
                    && e.ty().func().is_some_and(|f| {
                        f.params().len() == *params
                            && f.results().len() == *results
                            && f.params().all(|p| p.is_i32())
                            && f.results().all(|r| r.is_i32())
                    })
            });
            if !ok {
                return Err(LoadError::Exports((*name).into()));
            }
        }
        let plugin = Plugin::new(module);
        let mut call = self
            .instance(&plugin, self.limits.sniff_fuel, 0)
            .map_err(|e| LoadError::Exports(format!("{e:?}")))?;
        let v = call
            .func::<(), i32>("koto_api_version")
            .and_then(|f| call.run(|s| f.call(s, ())))
            .map_err(|e| LoadError::Exports(format!("koto_api_version: {e:?}")))?;
        if v != API_VERSION {
            return Err(LoadError::ApiVersion(v));
        }
        Ok(plugin)
    }

    /// 斷路器與 panic 的防護：暫停中不呼叫；`crashed`、`timeout` 累計，其他結果歸零。
    fn guarded<T>(
        &self,
        plugin: &Plugin,
        f: impl FnOnce() -> Result<T, CallError>,
    ) -> Result<T, CallError> {
        if plugin.is_suspended() {
            return Err(CallError::Suspended);
        }
        let r = match catch_unwind(AssertUnwindSafe(f)) {
            Ok(r) => r,
            Err(_) => Err(CallError::Crashed("the plugin runtime panicked".into())),
        };
        match &r {
            Err(CallError::Crashed(_)) | Err(CallError::Timeout) => {
                let n = plugin.strikes.fetch_add(1, Ordering::SeqCst) + 1;
                if n >= STRIKES && !plugin.suspended.swap(true, Ordering::SeqCst) {
                    plugin.suspended_notice.store(true, Ordering::SeqCst);
                }
            }
            _ => plugin.strikes.store(0, Ordering::SeqCst),
        }
        r
    }

    fn instance(&self, plugin: &Plugin, fuel: u64, max_output: usize) -> Result<Call, CallError> {
        let mut store = Store::new(
            &self.engine,
            Guard {
                max_memory: self.limits.memory_bytes,
                hit_memory: false,
            },
        );
        store.limiter(|g| g as &mut dyn ResourceLimiter);
        store
            .set_fuel(fuel)
            .map_err(|e| CallError::Crashed(e.to_string()))?;
        // 牆鐘保險：從現在起滿 TICKS 格（多算一格，因為現在可能在格子中間）
        store.set_epoch_deadline(u64::from(TICKS) + 1);
        // 沒有任何匯入：實例化時什麼都不給
        let instance =
            Instance::new(&mut store, &plugin.module, &[]).map_err(|e| classify(&store, &e))?;
        let memory = match instance.get_export(&mut store, "memory") {
            Some(Extern::Memory(m)) => m,
            _ => return Err(CallError::BadOutput("no memory".into())),
        };
        Ok(Call {
            store,
            instance,
            memory,
            max_output,
        })
    }

    /// 內容分數（0～1000）。失敗或分數不在 0～1000 時回錯誤；呼叫端算 0 分，
    /// 用 [`Plugin::first_sniff_failure`] 決定要不要記 `plugin.sniff_failed`（extension-and-abi §2.6）。
    pub fn sniff(
        &self,
        plugin: &Plugin,
        format: &str,
        head: &[u8],
        ext: &str,
    ) -> Result<u16, CallError> {
        self.guarded(plugin, || {
            let mut c = self.instance(plugin, self.limits.sniff_fuel, 0)?;
            let (f, fl) = c.put(format.as_bytes())?;
            let (h, hl) = c.put(head)?;
            let (e, el) = c.put(ext.as_bytes())?;
            let func = c.func::<(i32, i32, i32, i32, i32, i32), i32>("koto_sniff")?;
            let score = c.run(|s| func.call(s, (f, fl, h, hl, e, el)))?;
            u16::try_from(score)
                .ok()
                .filter(|v| *v <= 1000)
                .ok_or_else(|| CallError::BadOutput(format!("sniff score {score} is not 0..=1000")))
        })
    }

    /// 讀：回傳外掛的 `read_output`（JSON 位元組，還沒驗收）。
    pub fn read(
        &self,
        plugin: &Plugin,
        format: &str,
        data: &[u8],
        input_json: &str,
    ) -> Result<Vec<u8>, CallError> {
        self.guarded(plugin, || {
            let mut c = self.instance(plugin, self.limits.fuel, self.limits.output_bytes)?;
            let (f, fl) = c.put(format.as_bytes())?;
            let (d, dl) = c.put(data)?;
            let (i, il) = c.put(input_json.as_bytes())?;
            let func = c.func::<(i32, i32, i32, i32, i32, i32), i32>("koto_read")?;
            let status = c.run(|s| func.call(s, (f, fl, d, dl, i, il)))?;
            c.output(status)
        })
    }

    /// 寫：回傳外掛的 `write_output`（JSON 位元組，還沒驗收）。
    pub fn write(
        &self,
        plugin: &Plugin,
        format: &str,
        input_json: &str,
    ) -> Result<Vec<u8>, CallError> {
        self.guarded(plugin, || {
            let mut c = self.instance(plugin, self.limits.fuel, self.limits.write_output_bytes)?;
            let (f, fl) = c.put(format.as_bytes())?;
            let (i, il) = c.put(input_json.as_bytes())?;
            let func = c.func::<(i32, i32, i32, i32), i32>("koto_write")?;
            let status = c.run(|s| func.call(s, (f, fl, i, il)))?;
            c.output(status)
        })
    }
}

/// 一次呼叫用的實例。
struct Call {
    store: Store<Guard>,
    instance: Instance,
    memory: Memory,
    max_output: usize,
}

fn classify(store: &Store<Guard>, e: &wasmtime::Error) -> CallError {
    if store.data().hit_memory {
        return CallError::OutOfMemory;
    }
    match e.downcast_ref::<Trap>() {
        Some(Trap::OutOfFuel) | Some(Trap::Interrupt) => CallError::Timeout,
        Some(t) => CallError::Crashed(t.to_string()),
        None => CallError::Crashed(e.to_string()),
    }
}

impl Call {
    fn func<P: wasmtime::WasmParams, R: wasmtime::WasmResults>(
        &mut self,
        name: &str,
    ) -> Result<TypedFunc<P, R>, CallError> {
        self.instance
            .get_typed_func::<P, R>(&mut self.store, name)
            .map_err(|e| CallError::Crashed(e.to_string()))
    }

    fn run<T>(
        &mut self,
        f: impl FnOnce(&mut Store<Guard>) -> wasmtime::Result<T>,
    ) -> Result<T, CallError> {
        match f(&mut self.store) {
            // 要不到記憶體卻沒有停下來的外掛，結果不可靠（extension-and-abi §2.6）
            Ok(_) if self.store.data().hit_memory => Err(CallError::OutOfMemory),
            Ok(v) => Ok(v),
            Err(e) => Err(classify(&self.store, &e)),
        }
    }

    /// 把輸入放進外掛的記憶體（`koto_alloc`），回傳位置與長度。
    fn put(&mut self, bytes: &[u8]) -> Result<(i32, i32), CallError> {
        let len = i32::try_from(bytes.len())
            .map_err(|_| CallError::BadOutput("input too large".into()))?;
        let alloc = self.func::<i32, i32>("koto_alloc")?;
        let ptr = self.run(|s| alloc.call(s, len))?;
        let at =
            usize::try_from(ptr).map_err(|_| CallError::BadOutput("negative pointer".into()))?;
        self.memory
            .write(&mut self.store, at, bytes)
            .map_err(|_| CallError::BadOutput("koto_alloc returned memory out of bounds".into()))?;
        Ok((ptr, len))
    }

    /// 讀出輸出：位置與大小要在外掛的記憶體裡、不超過上限。
    fn output(&mut self, status: i32) -> Result<Vec<u8>, CallError> {
        let p = self.func::<(), i32>("koto_output_ptr")?;
        let l = self.func::<(), i32>("koto_output_len")?;
        let ptr = self.run(|s| p.call(s, ()))?;
        let len = self.run(|s| l.call(s, ()))?;
        let (Ok(ptr), Ok(len)) = (usize::try_from(ptr), usize::try_from(len)) else {
            return Err(CallError::BadOutput(
                "negative output pointer or length".into(),
            ));
        };
        if len > self.max_output {
            return Err(CallError::BadOutput("output too large".into()));
        }
        // 先確認範圍在外掛的記憶體裡才配置：外掛亂報長度時不會白白配置一大塊
        let buf = ptr
            .checked_add(len)
            .and_then(|end| self.memory.data(&self.store).get(ptr..end))
            .ok_or_else(|| CallError::BadOutput("output out of bounds".into()))?
            .to_vec();
        match status {
            0 => Ok(buf),
            _ => {
                // 錯誤訊息最長 4 KB，在 UTF-8 字元邊界截斷（§2.6）
                let text = String::from_utf8_lossy(&buf);
                let mut end = text.len().min(4096);
                while !text.is_char_boundary(end) {
                    end -= 1;
                }
                Err(CallError::Error(text[..end].to_string()))
            }
        }
    }
}
