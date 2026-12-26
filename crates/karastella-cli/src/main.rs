//! `karastella` 命令列工具（改名前是 `kotonoha`）。
//!
//! 指令：`--help`、`--version`、`detect`、`convert`、`batch`、`validate`、`roundtrip`、`plugins`。
//! `batch` 的萬用字元（`*`、`?`）只在工作目錄內展開。
//! 外掛格式（`ext:<外掛 id>:<格式 id>`）照 extension-and-abi §2：外掛只從程式資料夾旁的
//! `extensions`（或 `--config` 的 `[plugins] search_paths`）載入，`--no-plugins` 全部不載入（settings Y-1）。
//!
//! 結束碼（diagnostics §5.12）：0 成功、1 有檔案失敗、2 用法錯誤、4 檢查沒通過。
//! 輸出照 diagnostics §4.3：代碼與英文 message，不在地化。

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use karastella_core::compare::{ReadFn, RoundtripError, Steps, WriteFn, roundtrip_with};
use karastella_core::diag::{ArgValue, Diagnostic, Severity};
use karastella_core::encoding::{
    Decision, EncodingRef as Encoding, Method, Options, label, parse_label,
};
use karastella_core::formats::read::{LineOrigins, ReadError, ReadOptions, ReadOutput};
use karastella_core::formats::write::{
    FileRole, LineEnding, OutFile, ReadingOutput, SubtitleLayout, TranslationOutput, WriteOptions,
    WriteOutput,
};
use karastella_core::formats::{FormatId, implemented, read_as};
use karastella_core::ir::{Document, Id};
use karastella_core::plugins::descriptor::Direction;
use karastella_core::plugins::host::{Calls, Found, Host, NoCalls, resolve_options};
use karastella_core::plugins::{State, scan};
use karastella_core::recognize::{self, Item, Outcome};
use karastella_core::sandbox::{Policy, ReadFailure, Sandbox};
use karastella_core::settings::{self, FileState, Settings};
use karastella_core::time::TimeContext;
use karastella_core::timecheck::check_times;
use karastella_core::validate::check_structure;
use karastella_plugin_runtime::Limits as PluginLimits;
use karastella_plugin_runtime::registry::Registry;

const ABOUT: &str = "karastella - detect, convert and check lyrics files

commands:
  detect     show the format and the encoding of a file
  convert    convert one file to another format
  batch      convert many files into one folder
  validate   report the problems in a file
  roundtrip  read a file, write it back and compare
  plugins    list the installed format plug-ins
";

const EXIT_CODES: &str =
    "exit status: 0 success, 1 a file failed, 2 wrong usage, 3 internal error, 4 check not passed";

const USAGE: &str = "usage: karastella --help | --version
       karastella detect    [common] [--encoding <label>] <file>
       karastella convert   [common] [--from <fmt>] [--to <fmt>] [--encoding <label>]
                          [--out-encoding <label>] [--bom | --no-bom] [--newline lf|crlf|cr]
                          [--reading ruby|dual_line|both|none] [--reading-bracket]
                          [--translation inline|separate|none]
                          [--layout same|separate] [--recognize info,prefix,split,layers] -o <out> <file>
       karastella batch     [common] [--from <fmt>] [--to <fmt>] [--encoding <label>]
                          [write options as convert] --outdir <dir> <dir or pattern with * ?>
       karastella validate  [common] [--from <fmt>] [--encoding <label>] [--recognize info,prefix,split,layers]
                          [--fail-on error|warning] <file>
       karastella roundtrip [common] [--from <fmt>] [--encoding <label>] [--via <fmt>] <file>
       karastella plugins   [common]
common: [--workdir <dir>] [--allow-broad-workdir] [--no-plugins]
settings: [--config <file>] for detect, convert, batch, validate, roundtrip and plugins; karastella.toml is not read otherwise
plugin options: [--plugin-option read.<key>=<value>] [--plugin-option write.<key>=<value>] for convert, batch, validate, roundtrip
formats: a2, simple, spec, dot, srt, vtt, ass, ext:<plugin id>:<format id>";

/// 標準輸出寫不出去（例：重新導向到檔案時磁碟滿了）；接收端先關掉的不算。結束時回 1。
static OUTPUT_LOST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 印一行到標準輸出。接收端先關掉（例：`| head`）是正常用法：之後的輸出丟掉，轉檔照樣做完；`println!` 會 panic。
macro_rules! outln {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        if let Err(e) = writeln!(std::io::stdout(), $($arg)*)
            && output_lost(&e)
        {
            OUTPUT_LOST.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }};
}

const EXIT_FILE: u8 = 1;
const EXIT_USAGE: u8 = 2;
const EXIT_INTERNAL: u8 = 3;
const EXIT_CHECK: u8 = 4;

fn main() -> ExitCode {
    ExitCode::from(guard(real_main))
}

/// 程式本身出錯（panic）時攔下，結束碼 3（diagnostics §5.12）；錯誤訊息與位置由預設的 panic hook 印出。
fn guard(f: impl FnOnce() -> u8 + std::panic::UnwindSafe) -> u8 {
    std::panic::catch_unwind(f).unwrap_or_else(|_| {
        eprintln!(
            "error: internal error in karastella {} (please report the message above)",
            karastella_core::VERSION
        );
        EXIT_INTERNAL
    })
}

fn output_lost(e: &std::io::Error) -> bool {
    e.kind() != std::io::ErrorKind::BrokenPipe
}

fn real_main() -> u8 {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("--version" | "-V") => {
            outln!("karastella {}", karastella_core::VERSION);
            Ok(())
        }
        Some("--help" | "-h" | "help") => help(),
        Some(cmd @ ("detect" | "convert" | "batch" | "validate" | "roundtrip" | "plugins")) => {
            if args[1..].iter().any(|a| a == "--help" || a == "-h") {
                help()
            } else {
                match Args::parse(cmd, &args[1..]) {
                    Ok(mut a) => run(cmd, &mut a),
                    Err(msg) => usage(&msg),
                }
            }
        }
        Some(other) => usage(&format!("unknown command `{other}`")),
        None => usage("no command given"),
    };
    match result {
        Ok(()) if OUTPUT_LOST.load(std::sync::atomic::Ordering::Relaxed) => {
            eprintln!("error: could not write all of the output");
            EXIT_FILE
        }
        Ok(()) => 0,
        Err(code) => code,
    }
}

/// 說明印到標準輸出、結束碼 0。
fn help() -> Result<(), u8> {
    outln!("{ABOUT}\n{USAGE}\n{EXIT_CODES}");
    Ok(())
}

fn usage(msg: &str) -> Result<(), u8> {
    eprintln!("error: {msg}\n{USAGE}");
    Err(EXIT_USAGE)
}

/// 解析好的參數。
#[derive(Default)]
struct Args {
    workdir: Option<PathBuf>,
    broad: bool,
    from: Option<Found>,
    to: Option<Found>,
    via: Option<Found>,
    /// `--no-plugins`：不載入任何外掛（settings Y-1）。
    no_plugins: bool,
    /// `--plugin-option read.<鍵>=<值>`、`write.<鍵>=<值>`（extension-and-abi §2.2）。
    plugin_options: Vec<(Direction, String, String)>,
    encoding: Option<&'static Encoding>,
    out_encoding: Option<&'static Encoding>,
    bom: Option<bool>,
    newline: Option<LineEnding>,
    reading: Option<ReadingOutput>,
    /// 讀音以括號內嵌（README §8.2、§10.4）。
    reading_bracket: bool,
    translation: Option<TranslationOutput>,
    /// 字幕格式的假名行與翻譯：同一個 cue（事件）／各自一個（README §10.3）。
    layout: Option<SubtitleLayout>,
    fail_on: Option<Severity>,
    out: Option<PathBuf>,
    outdir: Option<PathBuf>,
    /// 讀完之後的辨識。
    recognize: recognize::Options,
    /// 給了 `--recognize`。
    recognize_given: bool,
    /// `--config <檔>`（settings Y-1：CLI 不讀 karastella.toml，給了才讀這一份）。
    config: Option<PathBuf>,
    /// 照 `--config` 算出的設定；沒給時是內建預設。
    settings: Settings,
    file: PathBuf,
}

/// 格式代號（README §7、ir-reference §4.9）；外掛格式是 `ext:<外掛 id>:<格式 id>`。
fn format_arg(v: &str) -> Result<Found, String> {
    Found::parse(v).ok_or_else(|| format!("unknown format `{v}`"))
}

/// `--plugin-option` 的值：`read.<鍵>=<值>` 或 `write.<鍵>=<值>`。
fn plugin_option_arg(v: &str) -> Result<(Direction, String, String), String> {
    let bad = || format!("`{v}` is not read.<key>=<value> or write.<key>=<value>");
    let (key, value) = v.split_once('=').ok_or_else(bad)?;
    let (dir, key) = if let Some(k) = key.strip_prefix("read.") {
        (Direction::Read, k)
    } else if let Some(k) = key.strip_prefix("write.") {
        (Direction::Write, k)
    } else {
        return Err(bad());
    };
    if key.is_empty() {
        return Err(bad());
    }
    Ok((dir, key.to_string(), value.to_string()))
}

/// 編碼標籤在邊界解析（encoding-detection §7.7）。
fn encoding_arg(v: &str) -> Result<&'static Encoding, String> {
    parse_label(v).ok_or_else(|| format!("unknown or unusable encoding label `{v}`"))
}

impl Args {
    fn parse(cmd: &str, args: &[String]) -> Result<Args, String> {
        let mut a = Args::default();
        let mut files: Vec<PathBuf> = Vec::new();
        let mut it = args.iter();
        let allowed = |flag: &str| -> bool {
            match flag {
                "--workdir" | "--allow-broad-workdir" | "--no-plugins" => true,
                "--encoding" => cmd != "plugins",
                "--from" => cmd != "detect" && cmd != "plugins",
                "--to" | "--out-encoding" | "--bom" | "--no-bom" | "--newline" | "--reading"
                | "--reading-bracket" | "--translation" | "--layout" => {
                    cmd == "convert" || cmd == "batch"
                }
                "-o" => cmd == "convert",
                "--outdir" => cmd == "batch",
                "--fail-on" => cmd == "validate",
                "--via" => cmd == "roundtrip",
                "--recognize" => matches!(cmd, "convert" | "batch" | "validate"),
                "--plugin-option" => matches!(cmd, "convert" | "batch" | "validate" | "roundtrip"),
                "--config" => matches!(
                    cmd,
                    "detect" | "convert" | "batch" | "validate" | "roundtrip" | "plugins"
                ),
                _ => false,
            }
        };
        while let Some(arg) = it.next() {
            let (flag, inline) = match arg.split_once('=') {
                Some((f, v)) if f.starts_with('-') => (f, Some(v.to_string())),
                _ => (arg.as_str(), None),
            };
            if !flag.starts_with('-') || flag == "-" {
                files.push(PathBuf::from(arg));
                continue;
            }
            if !allowed(flag) {
                return Err(format!("unknown option `{flag}` for `{cmd}`"));
            }
            let mut value = || -> Result<String, String> {
                inline
                    .clone()
                    .or_else(|| it.next().cloned())
                    .ok_or_else(|| format!("`{flag}` needs a value"))
            };
            match flag {
                "--workdir" => a.workdir = Some(PathBuf::from(value()?)),
                "--allow-broad-workdir" => a.broad = true,
                "--no-plugins" => a.no_plugins = true,
                "--plugin-option" => a.plugin_options.push(plugin_option_arg(&value()?)?),
                "--encoding" => a.encoding = Some(encoding_arg(&value()?)?),
                "--out-encoding" => a.out_encoding = Some(encoding_arg(&value()?)?),
                "--from" => a.from = Some(format_arg(&value()?)?),
                "--to" => a.to = Some(format_arg(&value()?)?),
                "--via" => a.via = Some(format_arg(&value()?)?),
                "--bom" => a.bom = Some(true),
                "--no-bom" => a.bom = Some(false),
                "--reading-bracket" => a.reading_bracket = true,
                "--newline" => {
                    a.newline = Some(match value()?.as_str() {
                        "lf" => LineEnding::Lf,
                        "crlf" => LineEnding::Crlf,
                        "cr" => LineEnding::Cr,
                        v => return Err(format!("unknown newline `{v}`")),
                    });
                }
                "--reading" => {
                    a.reading = Some(match value()?.as_str() {
                        "ruby" => ReadingOutput::Ruby,
                        "none" => ReadingOutput::None,
                        "dual_line" => ReadingOutput::DualLine,
                        "both" => ReadingOutput::Both,
                        v => return Err(format!("unknown reading output `{v}`")),
                    });
                }
                "--translation" => {
                    a.translation = Some(match value()?.as_str() {
                        "inline" => TranslationOutput::Inline,
                        "separate" => TranslationOutput::Separate,
                        "none" => TranslationOutput::None,
                        v => return Err(format!("unknown translation output `{v}`")),
                    });
                }
                "--layout" => {
                    a.layout = Some(match value()?.as_str() {
                        "same" => SubtitleLayout::Same,
                        "separate" => SubtitleLayout::Separate,
                        v => return Err(format!("unknown subtitle layout `{v}`")),
                    });
                }
                "--fail-on" => {
                    a.fail_on = Some(match value()?.as_str() {
                        "error" => Severity::Error,
                        "warning" => Severity::Warning,
                        v => return Err(format!("unknown level `{v}`")),
                    });
                }
                "--config" => a.config = Some(PathBuf::from(value()?)),
                "--recognize" => {
                    a.recognize_given = true;
                    for part in value()?.split(',') {
                        match part.trim() {
                            "info" => a.recognize.info = true,
                            "prefix" => a.recognize.prefix = true,
                            "split" => a.recognize.split = true,
                            "layers" => a.recognize.layers = true,
                            v => return Err(format!("unknown recognition `{v}`")),
                        }
                    }
                }
                "-o" => a.out = Some(PathBuf::from(value()?)),
                "--outdir" => a.outdir = Some(PathBuf::from(value()?)),
                _ => unreachable!("checked by `allowed`"),
            }
        }
        if cmd == "plugins" {
            if !files.is_empty() {
                return Err("`plugins` takes no file".into());
            }
            return Ok(a);
        }
        let [file] = files.as_slice() else {
            return Err("expected exactly one input file".into());
        };
        a.file = file.clone();
        if cmd == "convert" && a.out.is_none() {
            return Err("`convert` needs -o <out>".into());
        }
        if cmd == "batch" && a.outdir.is_none() {
            return Err("`batch` needs --outdir <dir>".into());
        }
        Ok(a)
    }

    /// 這個方向的 `--plugin-option`（鍵, 值）。
    fn given(&self, dir: Direction) -> Vec<(String, String)> {
        self.plugin_options
            .iter()
            .filter(|(d, ..)| *d == dir)
            .map(|(_, k, v)| (k.clone(), v.clone()))
            .collect()
    }
}

/// 這次執行看得到的外掛（settings Y-1）。
struct Plugins {
    /// 搜尋路徑（已換成絕對路徑：相對路徑以程式資料夾為準）。
    dirs: Vec<PathBuf>,
    scan: karastella_core::plugins::Scan,
    registry: Option<Registry>,
}

/// 外掛與執行時的共用部分。
struct Ctx<'a> {
    a: &'a Args,
    host: Host<'a>,
    registry: Option<&'a Registry>,
}

impl Ctx<'_> {
    /// 印出外掛的事件（載入失敗、sniff 失敗、暫停）。
    fn events(&self) {
        let mut all = self
            .registry
            .map(Registry::take_diagnostics)
            .unwrap_or_default();
        all.extend(self.host.take_notes());
        for d in &all {
            eprintln!("{}", one_line(d));
        }
    }
}

fn program_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
}

/// 掃外掛（僅讀取描述檔，extension-and-abi §2.1）：沒給 `--config` 時是程式資料夾旁的 `extensions`、
/// 不看 Studio 的停用清單；給了照那一份的 `[plugins]`。
fn find_plugins(a: &Args) -> Result<Plugins, u8> {
    if a.no_plugins {
        return Ok(Plugins {
            dirs: Vec::new(),
            scan: karastella_core::plugins::Scan::default(),
            registry: None,
        });
    }
    let program = program_dir();
    let dirs: Vec<PathBuf> = a
        .settings
        .plugins
        .search_paths
        .iter()
        .filter_map(|p| {
            let p = PathBuf::from(p);
            if p.is_absolute() {
                Some(p)
            } else {
                program.as_ref().map(|d| d.join(p))
            }
        })
        .collect();
    let scan = scan(&dirs, &a.settings.plugins.disabled);
    let ready: Vec<_> = scan
        .found
        .iter()
        .filter_map(|f| match &f.state {
            State::Ready(d) => Some((f.folder.clone(), d.clone())),
            _ => None,
        })
        .collect();
    let mb = |n: i64| u64::try_from(n).unwrap_or(0).saturating_mul(1_000_000);
    let limits = PluginLimits {
        fuel: mb(a.settings.plugins.call_budget),
        sniff_fuel: mb(a.settings.plugins.sniff_budget),
        memory_bytes: usize::try_from(a.settings.plugins.memory_limit_mb)
            .unwrap_or(256)
            .saturating_mul(1024 * 1024),
        ..PluginLimits::default()
    };
    let registry = if ready.is_empty() {
        None
    } else {
        Some(Registry::new(limits, ready).map_err(|e| {
            eprintln!("error: cannot start the plugin runtime ({e})");
            EXIT_FILE
        })?)
    };
    Ok(Plugins {
        dirs,
        scan,
        registry,
    })
}

fn run(cmd: &str, a: &mut Args) -> Result<(), u8> {
    let sandbox = open_sandbox(a, &[])?;
    load_config(&sandbox, a, cmd)?;
    let a: &Args = a;
    let plugins = find_plugins(a)?;
    if cmd == "plugins" {
        return cmd_plugins(a, &plugins);
    }
    for d in &plugins.scan.diagnostics {
        eprintln!("{}", one_line(d));
    }
    // 工作目錄不得包含外掛搜尋路徑，也不得位於其中（sandbox-paths §3.5）
    let sandbox = if plugins.dirs.is_empty() {
        sandbox
    } else {
        open_sandbox(a, &plugins.dirs)?
    };
    let calls: &dyn Calls = match &plugins.registry {
        Some(r) => r,
        None => &NoCalls,
    };
    let ctx = Ctx {
        a,
        host: Host::new(
            plugins.registry.iter().flat_map(Registry::descriptors),
            calls,
        ),
        registry: plugins.registry.as_ref(),
    };
    if cmd == "batch" {
        return cmd_batch(&ctx, &sandbox);
    }
    let bytes = read_file(&sandbox, &a.file, a.settings.limits.file_bytes)?;
    if cmd == "detect" {
        return cmd_detect(&ctx, &bytes, &ext_of(&a.file), enc_options(a));
    }
    let loaded = load(&ctx, &a.file, &bytes)?;
    match cmd {
        "convert" => cmd_convert(&ctx, &sandbox, &bytes, loaded),
        "validate" => cmd_validate(a, loaded.read),
        _ => cmd_roundtrip(&ctx, &loaded.format, loaded.read),
    }
}

/// `karastella plugins`：這個指令看得到的外掛與狀態（settings Y-1：標明是 CLI 看到的）。
fn cmd_plugins(a: &Args, p: &Plugins) -> Result<(), u8> {
    if a.no_plugins {
        outln!("plugins are off (--no-plugins)");
        return Ok(());
    }
    outln!("plugins seen by the command line:");
    for d in &p.dirs {
        let note = if d.is_dir() { "" } else { " (missing)" };
        outln!("search path: {}{note}", d.display());
    }
    if p.scan.found.is_empty() {
        outln!("no plugins");
    }
    for f in &p.scan.found {
        let name = f
            .folder
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let (state, desc) = match &f.state {
            State::Ready(d) => {
                let ok = p.registry.as_ref().is_some_and(|r| r.ensure_loaded(&d.id));
                (
                    if ok {
                        "loaded".to_string()
                    } else {
                        "load failed".to_string()
                    },
                    Some(d),
                )
            }
            State::Disabled(d) => ("disabled".to_string(), Some(d)),
            State::Rejected(e) => (format!("rejected ({}): {}", e.rule, e.detail), None),
            State::Duplicate { kept, .. } => (format!("duplicate of {}", kept.display()), None),
        };
        match desc {
            Some(d) => outln!("{name} {} {state}", d.version),
            None => outln!("{name} {state}"),
        }
        for fmt in desc
            .iter()
            .flat_map(|d| d.formats.iter().map(move |x| (d, x)))
        {
            let (d, x) = fmt;
            let mut can = Vec::new();
            if x.read {
                can.push("read");
            }
            if x.write {
                can.push("write");
            }
            let exts: Vec<String> = x.extensions.iter().map(|e| format!(".{e}")).collect();
            outln!(
                "  {} {} ({}; {})",
                d.format_id(x),
                x.name,
                exts.join(" "),
                can.join(", ")
            );
        }
    }
    for d in p.registry.iter().flat_map(Registry::take_diagnostics) {
        outln!("{}", one_line(&d));
    }
    Ok(())
}

fn ext_of(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn enc_options(a: &Args) -> Options {
    Options {
        specified: a.encoding.map(|e| (e, Method::Specified)),
        format_requires_utf8: false,
    }
}

/// 讀好的檔。
struct Loaded {
    format: Found,
    read: ReadOutput,
    /// 讀完之後的辨識改了文件（外掛格式因此不走原檔位元組捷徑）。
    recognized: bool,
}

/// 決定格式（`--from` 或偵測，外掛格式也一起比）並讀檔。
fn load(ctx: &Ctx<'_>, path: &Path, bytes: &[u8]) -> Result<Loaded, u8> {
    let a = ctx.a;
    let format = match &a.from {
        Some(f) => f.clone(),
        None => {
            let d = ctx.host.detect(bytes, &ext_of(path), enc_options(a));
            ctx.events();
            match d.format {
                Some(f) => f,
                None => {
                    for x in &d.diagnostics {
                        eprintln!("{}", one_line(x));
                    }
                    return Err(EXIT_FILE);
                }
            }
        }
    };
    let read_opts = ReadOptions {
        encoding: enc_options(a).specified,
        ..a.settings.read_options()
    };
    let given = a.given(Direction::Read);
    let mut read = match &format {
        Found::Builtin(f) => {
            if !given.is_empty() {
                eprintln!("error: --plugin-option read.* needs a plugin format to read");
                return Err(EXIT_USAGE);
            }
            read_doc(bytes, lrc_only(*f)?, &read_opts)?
        }
        Found::Ext(id) => {
            let f = ext_format(ctx, id).map_err(|m| {
                eprintln!("{m}");
                EXIT_FILE
            })?;
            if !f.desc.read {
                eprintln!("error: `{id}` cannot read files");
                return Err(EXIT_FILE);
            }
            let opts = resolve_options(
                &f.desc,
                Direction::Read,
                a.settings.plugins.options.get(id),
                None,
                &given,
            )
            .map_err(|e| {
                eprintln!("error: {e}");
                EXIT_USAGE
            })?;
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
            let r = ctx.host.read(f, bytes, &read_opts, &opts, name.as_deref());
            ctx.events();
            r.map_err(|e| {
                eprintln!("error {}: {}", e.code, e.message);
                EXIT_FILE
            })?
        }
    };
    let mut recognized = false;
    if a.recognize.split || a.recognize.layers || a.recognize.info || a.recognize.prefix {
        let before = read.document.clone();
        let out = recognize::run(&mut read.document, &read.origins, &a.recognize);
        print_recognition(&out, &Places::new(&read.document, &read.origins));
        recognized = read.document != before;
    }
    Ok(Loaded {
        format,
        read,
        recognized,
    })
}

/// 找外掛格式；沒有（外掛沒裝、停用或 `--no-plugins`）時回說明。
fn ext_format<'h>(
    ctx: &'h Ctx<'_>,
    id: &str,
) -> Result<&'h karastella_core::plugins::host::ExtFormat, String> {
    ctx.host.find(id).ok_or_else(|| {
        let why = if ctx.a.no_plugins {
            "plugins are off (--no-plugins)"
        } else {
            "no installed plugin provides it"
        };
        format!("error: format `{id}` is not available: {why}")
    })
}

/// 辨識結果（diagnostics §4.3：開了 `--recognize` 時印出）。
fn print_recognition(out: &Outcome, at: &Places<'_>) {
    if out.items.is_empty() && out.diagnostics.is_empty() {
        outln!("recognized: nothing");
        return;
    }
    outln!("recognized:");
    for item in &out.items {
        let line = match item {
            Item::Moved { line, track, pair } => match pair {
                Some(p) => format!(
                    "moved {} to {} (pair {})",
                    at.line(*line),
                    at.track(*track),
                    at.line(*p)
                ),
                None => format!("moved {} to {} (no pair)", at.line(*line), at.track(*track)),
            },
            Item::Reading {
                line,
                host,
                basis,
                unresolved,
            } if unresolved.is_empty() => format!(
                "reading {} merged into {} ({basis:?})",
                at.line(*line),
                at.line(*host)
            ),
            Item::Reading {
                line,
                host,
                basis,
                unresolved,
            } => format!(
                "reading {} partly merged into {} ({basis:?}); not aligned: {}",
                at.line(*line),
                at.line(*host),
                unresolved.join(" / ")
            ),
            Item::Unaligned { line, host } => {
                format!("unaligned reading {} on {}", at.line(*line), at.line(*host))
            }
            Item::GroupSkipped { lines, why } => {
                format!("group not split ({why:?}): {}", at.lines(lines))
            }
            Item::Reordered { lines } => format!("reordered {}", at.lines(lines)),
            Item::LostTimes { line, count } => {
                format!("{count} times of {} could not be kept", at.line(*line))
            }
            Item::ReadingsRemoved { line, count } => {
                format!("{count} readings removed from moved {}", at.line(*line))
            }
            Item::MadeIndependent { line } => {
                format!("{} reading timing made independent", at.line(*line))
            }
            Item::Reanchored { tag, from, to } => {
                format!(
                    "header tag {} re-anchored from {} to {}",
                    tag + 1,
                    at.line(*from),
                    at.line(*to)
                )
            }
            Item::NoRaw { line } => {
                format!("reading {} has no original text to keep", at.line(*line))
            }
            Item::MaybeWrong { kind, track } => match track {
                Some(t) => format!("{} may be misclassified ({kind:?})", at.track(*t)),
                None => format!("the split may be wrong ({kind:?})"),
            },
            Item::Repaired { line, from, to } => format!(
                "{} re-paired from {} to {}",
                at.line(*line),
                at.line(*from),
                at.line(*to)
            ),
            Item::Incomplete => "auto-split did not finish; nothing was split".to_string(),
            Item::CueLine { cue, line, row } => format!(
                "{} split out of cue {} (text row {})",
                at.line(*line),
                at.line(*cue),
                row + 1
            ),
            Item::LayerCopy { line, copies } => format!(
                "effect layers of {} kept as passthrough: {}",
                at.line(*line),
                at.lines(copies)
            ),
            Item::InfoLine { line } => format!("{} marked as an info line", at.line(*line)),
            Item::TitleDisplay { line } => format!("display title taken from {}", at.line(*line)),
            Item::CreditAdded { line, role } => {
                format!("credit ({role:?}) taken from {}", at.line(*line))
            }
            Item::EndMark { line } => format!("{} marked as the end marker", at.line(*line)),
            Item::Prefix { line, singers, .. } => format!(
                "singer prefix of {} removed ({} singers)",
                at.line(*line),
                singers.len()
            ),
            Item::Continued { line, singers } => format!(
                "{} continues the previous singers ({})",
                at.line(*line),
                singers.len()
            ),
            Item::SingerAdded { .. } => "a singer was added".to_string(),
            Item::SingerReading { .. } => "a singer reading was taken from a prefix".to_string(),
        };
        outln!("  {line}");
    }
    for d in &out.diagnostics {
        outln!("  {}", one_line_at(d, Some(at)));
    }
}

/// CLI 的位置寫法（diagnostics §3.4）：有原檔位置時印原檔的行（`line L`）；
/// 只有 IR 位置時印軌與行的序號（`track T #N`，都從 1 起，照目前的 IR）。不印識別碼。
struct Places<'a> {
    doc: &'a Document,
    origins: &'a LineOrigins,
}

impl<'a> Places<'a> {
    fn new(doc: &'a Document, origins: &'a LineOrigins) -> Places<'a> {
        Places { doc, origins }
    }

    /// 讀檔當下有原檔行號的照原檔（之後搬到別的軌、併進讀音的也一樣）；否則照目前的序號。
    fn line(&self, id: Id) -> String {
        if let Some((src, _)) = self.origins.order.get(&id) {
            return format!("line {src}");
        }
        self.doc
            .tracks
            .iter()
            .enumerate()
            .find_map(|(ti, t)| {
                t.lines
                    .iter()
                    .position(|l| l.id == id)
                    .map(|li| format!("track {} #{}", ti + 1, li + 1))
            })
            .unwrap_or_else(|| "a removed line".to_string())
    }

    fn lines(&self, ids: &[Id]) -> String {
        ids.iter()
            .map(|x| self.line(*x))
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn track(&self, id: Id) -> String {
        match self.doc.tracks.iter().position(|t| t.id == id) {
            Some(i) => format!("track {}", i + 1),
            None => "a removed track".to_string(),
        }
    }

    /// 診斷的位置：原檔位置優先，其次是行，再其次是軌。
    fn of(&self, d: &Diagnostic) -> String {
        let Some(a) = d.at.as_ref() else {
            return String::new();
        };
        match (a.src_line, a.src_col, a.line, a.track) {
            (Some(l), Some(c), ..) => format!(" (line {l}, col {c})"),
            (Some(l), None, ..) => format!(" (line {l})"),
            (None, _, Some(line), _) => format!(" ({})", self.line(line)),
            (None, _, None, Some(t)) => format!(" ({})", self.track(t)),
            _ => String::new(),
        }
    }
}

/// 還沒有 reader／writer 的格式（WebVTT、ASS）。
fn lrc_only(f: FormatId) -> Result<FormatId, u8> {
    if implemented(f) {
        Ok(f)
    } else {
        eprintln!("error: reading `{f}` is not implemented yet");
        Err(EXIT_FILE)
    }
}

fn read_doc(bytes: &[u8], format: FormatId, opts: &ReadOptions) -> Result<ReadOutput, u8> {
    let r = read_as(format, bytes, opts).ok_or_else(|| {
        eprintln!("error: reading `{format}` is not implemented yet");
        EXIT_FILE
    })?;
    r.map_err(|e: ReadError| {
        eprintln!("error {}: {}", e.code, e.message);
        EXIT_FILE
    })
}

/// 共用的工作目錄選項（sandbox-paths §6.3）。
/// `--config <檔>`（settings Y-1）：讀那一份設定；壞掉時不轉檔。
/// 辨識：給了 `--recognize` 照旗標，沒給時照這份設定的 `[conventions]`；結尾標記的詞一律照設定。
/// `roundtrip` 不辨識（比的是 reader 讀到的樣子；讀回來那一邊只跑模擬讀回的固定設定），也不用 `[output]`
/// （往返一律照原檔的寫法）：設定檔只提供外掛、上限與讀檔的設定。
fn load_config(sandbox: &Sandbox, a: &mut Args, cmd: &str) -> Result<(), u8> {
    let Some(path) = a.config.clone() else {
        return Ok(());
    };
    let bytes = sandbox.read(&path, settings::MAX_BYTES).map_err(|e| {
        match e {
            ReadFailure::TooLarge { .. } => {
                eprintln!(
                    "error settings.corrupt: {} is larger than 1 MB",
                    path.display()
                );
            }
            ReadFailure::Io(e) => eprintln!("error {}: {}", e.code, e.detail),
        }
        EXIT_FILE
    })?;
    let loaded = settings::parse_global(&bytes);
    for d in &loaded.diagnostics {
        eprintln!("{} ({})", one_line(d), path.display());
    }
    if loaded.state == FileState::Corrupt {
        return Err(EXIT_FILE);
    }
    a.settings = Settings::resolve(&[&loaded.layer]);
    if cmd == "roundtrip" {
        return Ok(());
    }
    if a.recognize_given {
        a.recognize.end_words = Some(a.settings.conventions.end_marker_words.clone());
        a.recognize.all_names = Some(a.settings.conventions.all_names.clone());
        a.recognize.no_position_fill = !a.settings.conventions.recognize_position_fill;
    } else {
        a.recognize = a.settings.recognize_options();
    }
    Ok(())
}

fn open_sandbox(a: &Args, plugin_dirs: &[PathBuf]) -> Result<Sandbox, u8> {
    let dir = match &a.workdir {
        Some(d) => d.clone(),
        None => std::env::current_dir().map_err(|e| {
            eprintln!("error io.read_failed: cannot read the current directory ({e})");
            EXIT_FILE
        })?,
    };
    let policy = Policy {
        broad_confirmed: a.broad,
        program_dir: program_dir(),
        plugin_dirs: plugin_dirs.to_vec(),
        ..Policy::default()
    };
    Sandbox::open(&dir, &policy).map_err(|e| {
        eprintln!("error {}: {}", e.code, e.detail);
        if e.code == "io.sandbox_denied" {
            eprintln!("hint: pass --workdir <dir>, or --allow-broad-workdir to confirm");
        }
        EXIT_FILE
    })
}

fn read_file(sandbox: &Sandbox, path: &Path, max_bytes: u64) -> Result<Vec<u8>, u8> {
    sandbox.read(path, max_bytes).map_err(|e| {
        match e {
            ReadFailure::TooLarge { limit, actual } => {
                eprintln!(
                    "error limit.file_size: {actual} bytes exceeds the limit of {limit} bytes"
                );
            }
            ReadFailure::Io(e) => eprintln!("error {}: {}", e.code, e.detail),
        }
        EXIT_FILE
    })
}

fn cmd_detect(ctx: &Ctx<'_>, bytes: &[u8], ext: &str, enc: Options) -> Result<(), u8> {
    let d = ctx.host.detect(bytes, ext, enc);
    ctx.events();
    // 分數是千分比；印到小數第二位（和內建格式的百分點相同）
    match &d.format {
        Some(f) => outln!("format: {} (score {})", f.as_str(), pct(d.score / 10)),
        None => outln!("format: unknown (best score {})", pct(d.score / 10)),
    }
    let cands: Vec<String> = d
        .candidates
        .iter()
        .map(|(f, s)| format!("{} {}", f.as_str(), pct(*s / 10)))
        .collect();
    outln!("candidates: {}", cands.join(", "));
    print_encoding(&d.encoding);
    let all: Vec<&Diagnostic> = d
        .encoding
        .diagnostics
        .iter()
        .chain(d.diagnostics.iter())
        .collect();
    if !all.is_empty() {
        outln!("diagnostics:");
        for x in all {
            outln!("  {}", one_line(x));
        }
    }
    Ok(())
}

fn print_diagnostics(title: &str, list: &[Diagnostic], places: Option<&Places<'_>>) {
    if !list.is_empty() {
        outln!("{title}:");
        for x in list {
            outln!("  {}", one_line_at(x, places));
        }
    }
}

/// 寫檔選項（ir-reference §9：命令列旗標 ＞ 原檔的寫法 ＞ `--config` 的設定 ＞ 內建預設）。
/// 外掛格式的寫檔選項只用到和格式無關的部分（extension-and-abi §2.5），照 A2 算。
fn convert_options(a: &Args, doc: &Document) -> (Found, WriteOptions) {
    let src_format = doc
        .source
        .as_ref()
        .and_then(|s| format_arg(&s.format).ok())
        .unwrap_or(Found::Builtin(FormatId::A2));
    let to = a.to.clone().unwrap_or(src_format);
    let carrier = match &to {
        Found::Builtin(f) => *f,
        Found::Ext(_) => FormatId::A2,
    };
    let mut opts = a.settings.write_options(doc, carrier);
    if let Some(e) = a.out_encoding {
        opts.encoding = e;
    }
    if let Some(b) = a.bom {
        opts.bom = b;
    }
    if let Some(n) = a.newline {
        opts.newline = n;
    }
    if let Some(r) = a.reading {
        opts.reading = r;
    }
    if a.reading_bracket {
        opts.reading_bracket = true;
    }
    if let Some(t) = a.translation {
        opts.translation = t;
    }
    if let Some(l) = a.layout {
        opts.subtitle_layout = l;
    }
    (to, opts)
}

fn cmd_convert(ctx: &Ctx<'_>, sandbox: &Sandbox, bytes: &[u8], loaded: Loaded) -> Result<(), u8> {
    let a = ctx.a;
    let read = loaded.read;
    let doc = read.document;
    let (to, opts) = convert_options(a, &doc);
    print_diagnostics(
        "read diagnostics",
        &read.diagnostics,
        Some(&Places::new(&doc, &read.origins)),
    );
    let out = write_any(ctx, &doc, &to, &opts, Some(bytes), loaded.recognized).map_err(
        |(code, msg)| {
            eprintln!("{msg}");
            code
        },
    )?;
    let path = a.out.clone().unwrap_or_default();
    let translations = translation_files(&path, &out);
    // 另存的翻譯檔名是程式取的，不能蓋掉輸入檔；寫任何檔之前先檢查
    if let Some((bad, _)) = translations
        .iter()
        .find(|(p, _)| same_workdir_file(sandbox, p, &a.file))
    {
        eprintln!(
            "error: the translation file {} would overwrite the input file; choose another -o name",
            bad.display()
        );
        return Err(EXIT_FILE);
    }
    sandbox
        .write_atomic(&path, &out.files[0].bytes)
        .map_err(|e| {
            eprintln!("error {}: {}", e.code, e.detail);
            EXIT_FILE
        })?;
    outln!("wrote: {} ({})", path.display(), to.as_str());
    if let Some(d) = extension_note(&path, &to, &out.files[0].ext) {
        outln!("  {}", one_line_at(&d, None));
    }
    for (extra, f) in translations {
        sandbox.write_atomic(&extra, &f.bytes).map_err(|e| {
            eprintln!("error {}: {}", e.code, e.detail);
            EXIT_FILE
        })?;
        outln!("wrote: {} (translation)", extra.display());
    }
    print_losses(&out);
    Ok(())
}

/// 兩個路徑是不是工作目錄裡的同一個檔（不在工作目錄裡的寫不到，不算）。Windows 與 macOS 的檔名不分大小寫。
fn same_workdir_file(sandbox: &Sandbox, a: &Path, b: &Path) -> bool {
    let key = |p: &Path| {
        let s = sandbox
            .to_workdir_relative(p)
            .ok()?
            .to_string_lossy()
            .into_owned();
        Some(if cfg!(any(windows, target_os = "macos")) {
            s.to_lowercase()
        } else {
            s
        })
    };
    key(a).is_some_and(|x| key(b) == Some(x))
}

/// 另存的翻譯檔與它的路徑：主檔名加「.後綴」（lrc-family §7.5、formats/README §8.2）。
fn translation_files<'o>(main: &Path, out: &'o WriteOutput) -> Vec<(PathBuf, &'o OutFile)> {
    let stem = main
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    out.files
        .iter()
        .filter(|f| matches!(f.role, FileRole::Translation(_)))
        .map(|f| {
            let name = format!("{stem}.{}.{}", f.suffix.clone().unwrap_or_default(), f.ext);
            (main.with_file_name(name), f)
        })
        .collect()
}

/// `*` 與 `?` 的比對（只看一個路徑元件）。對不上時只退回最近的 `*`，不逐種組合試。
fn wildcard(pat: &[char], name: &[char]) -> bool {
    let (mut p, mut n) = (0, 0);
    // 最近的 `*` 後面從哪裡開始、那時比到名稱的第幾個字
    let mut star: Option<(usize, usize)> = None;
    while n < name.len() {
        match pat.get(p) {
            Some('*') => {
                p += 1;
                star = Some((p, n));
            }
            Some(&c) if c == '?' || c == name[n] => {
                p += 1;
                n += 1;
            }
            _ => {
                let Some((after, at)) = star else {
                    return false;
                };
                p = after;
                n = at + 1;
                star = Some((after, n));
            }
        }
    }
    pat[p..].iter().all(|&c| c == '*')
}

/// 仕様書的行頭型取成 `.kra`（那是卡拉 OK 型的副檔名）：印出提示，不改檔名（lrc-family §7.10）。
fn extension_note(path: &Path, to: &Found, suggested: &str) -> Option<Diagnostic> {
    let chosen = path.extension()?.to_str()?;
    (matches!(to, Found::Builtin(FormatId::Spec))
        && chosen.eq_ignore_ascii_case("kra")
        && !suggested.eq_ignore_ascii_case(chosen))
    .then(|| {
        Diagnostic::new(
            karastella_core::diag::Severity::Info,
            "export.extension_mismatch",
            format!("suggested .{suggested}, chosen .{chosen}"),
        )
        .arg("suggested", format!(".{suggested}"))
        .arg("chosen", format!(".{chosen}"))
    })
}

/// 展開輸入：資料夾＝裡面的檔（不往下找）；有 `*`、`?` 的元件在工作目錄內展開。
fn expand(sandbox: &Sandbox, pattern: &str) -> Result<Vec<PathBuf>, String> {
    let has_glob = |s: &str| s.contains(['*', '?']);
    if !has_glob(pattern) {
        let p = PathBuf::from(pattern);
        return Ok(match sandbox.list_dir(&p) {
            Ok(entries) => entries
                .into_iter()
                .filter(|e| !e.is_dir && !e.is_link)
                .map(|e| p.join(e.name))
                .collect(),
            Err(_) => vec![p],
        });
    }
    let parts: Vec<String> = Path::new(pattern)
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    let mut current: Vec<PathBuf> = vec![PathBuf::new()];
    for (i, part) in parts.iter().enumerate() {
        let last = i + 1 == parts.len();
        let mut next = Vec::new();
        for dir in &current {
            if !has_glob(part) {
                next.push(dir.join(part));
                continue;
            }
            let shown = if dir.as_os_str().is_empty() {
                PathBuf::from(".")
            } else {
                dir.clone()
            };
            let entries = sandbox
                .list_dir(&shown)
                .map_err(|e| format!("{}: {}", e.code, e.detail))?;
            let pat: Vec<char> = part.chars().collect();
            for e in entries {
                let name: Vec<char> = e.name.chars().collect();
                if !e.is_link && e.is_dir != last && wildcard(&pat, &name) {
                    next.push(dir.join(&e.name));
                }
            }
        }
        current = next;
    }
    Ok(current)
}

fn cmd_batch(ctx: &Ctx<'_>, sandbox: &Sandbox) -> Result<(), u8> {
    let a = ctx.a;
    let outdir = a.outdir.clone().unwrap_or_default();
    let inputs = expand(sandbox, &a.file.to_string_lossy()).map_err(|e| {
        eprintln!("error {e}");
        EXIT_FILE
    })?;
    if inputs.is_empty() {
        eprintln!("error: no input files match `{}`", a.file.display());
        return Err(EXIT_FILE);
    }
    sandbox.create_dir_all(&outdir).map_err(|e| {
        eprintln!("error {}: {}", e.code, e.detail);
        EXIT_FILE
    })?;
    let mut failed = 0usize;
    let mut used: Vec<PathBuf> = Vec::new();
    for input in &inputs {
        match batch_one(ctx, sandbox, input, &outdir, &inputs, &used) {
            Ok((out, n)) => {
                let names: Vec<String> = out.iter().map(|p| p.display().to_string()).collect();
                outln!(
                    "ok {} -> {} ({n} losses)",
                    input.display(),
                    names.join(", ")
                );
                used.extend(out);
            }
            Err(msg) => {
                failed += 1;
                outln!("error {}: {msg}", input.display());
            }
        }
    }
    outln!(
        "{} files, {} converted, {failed} failed",
        inputs.len(),
        inputs.len() - failed
    );
    if failed > 0 { Err(EXIT_FILE) } else { Ok(()) }
}

fn batch_one(
    ctx: &Ctx<'_>,
    sandbox: &Sandbox,
    input: &Path,
    outdir: &Path,
    inputs: &[PathBuf],
    used: &[PathBuf],
) -> Result<(Vec<PathBuf>, usize), String> {
    let a = ctx.a;
    let bytes = read_file(sandbox, input, a.settings.limits.file_bytes)
        .map_err(|_| "cannot read".to_string())?;
    let loaded =
        load(ctx, input, &bytes).map_err(|_| "cannot read as a known format".to_string())?;
    let doc = loaded.read.document;
    let (to, opts) = convert_options(a, &doc);
    let out = write_any(ctx, &doc, &to, &opts, Some(&bytes), loaded.recognized)
        .map_err(|(_, msg)| msg.trim_start_matches("error ").to_string())?;
    let stem = input
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let path = outdir.join(format!("{stem}.{}", out.files[0].ext));
    let mut targets = vec![(path.clone(), &out.files[0])];
    targets.extend(translation_files(&path, &out));
    // 主檔與另存的翻譯檔都先檢查，全部沒問題才開始寫
    for (path, _) in &targets {
        if used.contains(path) {
            return Err(format!(
                "output name {} is already used in this batch",
                path.display()
            ));
        }
        if inputs.iter().any(|i| same_workdir_file(sandbox, path, i)) {
            return Err(format!(
                "output {} would overwrite an input file",
                path.display()
            ));
        }
    }
    for (path, f) in &targets {
        sandbox
            .write_atomic(path, &f.bytes)
            .map_err(|e| format!("{}: {}", e.code, e.detail))?;
    }
    Ok((
        targets.into_iter().map(|(p, _)| p).collect(),
        out.losses.iter().map(|l| l.count).sum(),
    ))
}

/// 寫內建格式或外掛格式。外掛格式：辨識改過的文件不走原檔位元組捷徑。
/// 錯誤是（結束碼, 要印出的一行）。
fn write_any(
    ctx: &Ctx<'_>,
    doc: &Document,
    to: &Found,
    opts: &WriteOptions,
    original: Option<&[u8]>,
    recognized: bool,
) -> Result<WriteOutput, (u8, String)> {
    let a = ctx.a;
    let given = a.given(Direction::Write);
    let r = match to {
        Found::Builtin(f) => {
            if !given.is_empty() {
                return Err((
                    EXIT_USAGE,
                    "error: --plugin-option write.* needs a plugin format to write".into(),
                ));
            }
            ctx.host.write_builtin(doc, opts, original).ok_or_else(|| {
                (
                    EXIT_FILE,
                    format!("error: writing `{f}` is not implemented yet"),
                )
            })?
        }
        Found::Ext(id) => {
            let f = ext_format(ctx, id).map_err(|m| (EXIT_FILE, m))?;
            if !f.desc.write {
                return Err((EXIT_FILE, format!("error: `{id}` cannot write files")));
            }
            let popts = resolve_options(
                &f.desc,
                Direction::Write,
                a.settings.plugins.options.get(id),
                doc.source.as_ref().map(|s| &s.options),
                &given,
            )
            .map_err(|e| (EXIT_USAGE, format!("error: {e}")))?;
            let original = if recognized { None } else { original };
            let r = ctx
                .host
                .write(f, doc, opts, &popts, &a.settings.limits, original);
            ctx.events();
            r
        }
    };
    r.map_err(|e| {
        (
            EXIT_FILE,
            format!(
                "error {}: {} ({} positions)",
                e.code,
                e.message,
                e.positions.len()
            ),
        )
    })
}

fn print_losses(out: &WriteOutput) {
    for l in &out.losses {
        outln!("loss {}: {}", l.code, l.count);
    }
    for n in &out.notices {
        outln!("notice {}", one_line(n));
    }
}

fn cmd_validate(a: &Args, read: ReadOutput) -> Result<(), u8> {
    let doc = read.document;
    let mut all = read.diagnostics;
    // 驗證的診斷：同一個代碼最多照讀檔的上限（diagnostics §8；讀檔的那一部分 reader 已經截過）
    let mut checked = check_structure(&doc);
    checked.extend(check_times(
        &doc,
        TimeContext::without_audio(&doc).with_cap(a.settings.last_word_cap_ms),
    ));
    karastella_core::diag::cap_per_code(&mut checked, a.settings.limits.diags_per_code);
    all.extend(checked);
    print_diagnostics("diagnostics", &all, Some(&Places::new(&doc, &read.origins)));
    let worst = all.iter().map(|d| d.severity).min();
    outln!(
        "{} diagnostics ({} errors, {} warnings)",
        all.len(),
        all.iter().filter(|d| d.severity == Severity::Error).count(),
        all.iter()
            .filter(|d| d.severity == Severity::Warning)
            .count()
    );
    match (a.fail_on, worst) {
        (Some(level), Some(w)) if w <= level => Err(EXIT_CHECK),
        _ => Ok(()),
    }
}

/// 往返要用的寫與讀：內建格式直接用 core；外掛格式經外掛的宿主。讀回外掛格式時，和寫選項同名的讀選項
/// 照寫出時的解讀（寫出去的檔要用同一種解讀讀回來）。
fn roundtrip_steps<'c>(
    ctx: &'c Ctx<'_>,
    doc: &'c Document,
    via: &'c Found,
) -> Result<(Box<WriteFn<'c>>, Box<ReadFn<'c>>, bool), u8> {
    let a = ctx.a;
    match via {
        Found::Builtin(f) => {
            // read.* 已在讀檔時檢查過（讀的是內建格式就已經擋下）
            if !a.given(Direction::Write).is_empty() {
                eprintln!("error: --plugin-option write.* needs a plugin format to write");
                return Err(EXIT_USAGE);
            }
            let f = *f;
            Ok((
                Box::new(move |o| ctx.host.write_builtin(doc, o, None)),
                Box::new(move |b, o| karastella_core::formats::read_as(f, b, o)),
                matches!(f, FormatId::Srt | FormatId::Vtt | FormatId::Ass),
            ))
        }
        Found::Ext(id) => {
            let f = ext_format(ctx, id).map_err(|m| {
                eprintln!("{m}");
                EXIT_FILE
            })?;
            if !(f.desc.read && f.desc.write) {
                eprintln!("error: `{id}` cannot both write and read files");
                return Err(EXIT_FILE);
            }
            let configured = a.settings.plugins.options.get(id);
            let wopts = resolve_options(
                &f.desc,
                Direction::Write,
                configured,
                doc.source.as_ref().map(|s| &s.options),
                &a.given(Direction::Write),
            );
            let mut ropts = resolve_options(
                &f.desc,
                Direction::Read,
                configured,
                None,
                &a.given(Direction::Read),
            );
            let (Ok(wopts), Ok(r)) = (&wopts, &mut ropts) else {
                let e = wopts.err().or(ropts.err()).unwrap_or_default();
                eprintln!("error: {e}");
                return Err(EXIT_USAGE);
            };
            for (k, v) in wopts {
                if let Some(slot) = r.get_mut(k) {
                    *slot = v.clone();
                }
            }
            let (wopts, ropts) = (wopts.clone(), r.clone());
            let limits = a.settings.limits;
            Ok((
                Box::new(move |o| {
                    let r = ctx.host.write(f, doc, o, &wopts, &limits, None);
                    ctx.events();
                    Some(r)
                }),
                Box::new(move |b, o| {
                    let r = ctx.host.read(f, b, o, &ropts, None);
                    ctx.events();
                    Some(r)
                }),
                !f.desc.offset_tag,
            ))
        }
    }
}

fn cmd_roundtrip(ctx: &Ctx<'_>, format: &Found, read: ReadOutput) -> Result<(), u8> {
    let a = ctx.a;
    let via = a.via.as_ref().unwrap_or(format);
    let doc = read.document;
    let (write, read_back, offset_baked) = roundtrip_steps(ctx, &doc, via)?;
    let steps = Steps {
        write: &*write,
        offset_baked,
        read: &*read_back,
    };
    // 寫法、讀回來的編碼與比對的設定都在 core（compare::roundtrip_with；README §6）
    let r = roundtrip_with(&doc, format, via, &steps, None).map_err(|e| {
        match e {
            RoundtripError::NotImplemented => {
                eprintln!("error: `{}` is not implemented yet", via.as_str());
            }
            RoundtripError::Write(e) => eprintln!(
                "error {}: {} ({} positions)",
                e.code,
                e.message,
                e.positions.len()
            ),
            RoundtripError::Read(e) => eprintln!("error {}: {}", e.code, e.message),
        }
        EXIT_FILE
    })?;
    outln!(
        "roundtrip: {} -> {} -> {}",
        format.as_str(),
        via.as_str(),
        via.as_str()
    );
    print_losses(&r.written);
    if r.diffs.is_empty() {
        outln!("same");
        Ok(())
    } else {
        for d in r.diffs.iter().take(20) {
            outln!("diff {d}");
        }
        if r.diffs.len() > 20 {
            outln!("... {} more", r.diffs.len() - 20);
        }
        Err(EXIT_CHECK)
    }
}

fn pct(score: u32) -> String {
    format!("{}.{:02}", score / 100, score % 100)
}

fn method_name(m: Method) -> &'static str {
    match m {
        Method::Specified => "specified",
        Method::Remembered => "remembered",
        Method::Bom => "bom",
        Method::Container => "container",
        Method::Format => "format",
        Method::Detected => "detected",
        Method::Fallback => "fallback",
    }
}

/// encoding-detection §7.6：採用的編碼、決定的方式、級距與值、偵測結果、候選、依據的數字。
fn print_encoding(e: &Decision) {
    let level = e
        .level
        .map(|l| format!(", {} ({})", l.name(), l.value()))
        .unwrap_or_default();
    outln!(
        "encoding: {} ({}{level}), bom: {}",
        e.label(),
        method_name(e.method),
        if e.bom() { "yes" } else { "no" }
    );
    if let Some((det, lv)) = e.detected
        && (det != e.encoding || e.method != Method::Detected)
    {
        outln!("detected: {} ({})", label(det), lv.name());
    }
    if !e.alternatives.is_empty() {
        let alts: Vec<String> = e.alternatives.iter().map(|x| label(x)).collect();
        outln!("alternatives: {}", alts.join(", "));
    }
    let ev = e.evidence;
    outln!(
        "evidence: high_bytes={} utf8_valid_multibyte={} utf8_errors={} zero_even={} zero_odd={}",
        ev.high_bytes,
        ev.utf8_valid_multibyte,
        ev.utf8_errors,
        ev.zero_even,
        ev.zero_odd
    );
}

fn one_line(d: &Diagnostic) -> String {
    one_line_at(d, None)
}

/// 一行的診斷；有 `places` 時，只有 IR 位置的診斷也印位置（diagnostics §3.4）。
fn one_line_at(d: &Diagnostic, places: Option<&Places<'_>>) -> String {
    let sev = format!("{:?}", d.severity).to_lowercase();
    let args: Vec<String> = d
        .args
        .iter()
        .map(|(k, v)| match v {
            ArgValue::Int(i) => format!("{k}={i}"),
            ArgValue::Str(s) => format!("{k}={s}"),
        })
        .collect();
    let args = if args.is_empty() {
        String::new()
    } else {
        format!(" [{}]", args.join(" "))
    };
    let at = match places {
        Some(p) => p.of(d),
        None => {
            d.at.as_ref()
                .and_then(|a| a.src_line.map(|l| (l, a.src_col)))
                .map(|(l, c)| match c {
                    Some(c) => format!(" (line {l}, col {c})"),
                    None => format!(" (line {l})"),
                })
                .unwrap_or_default()
        }
    };
    format!("{sev} {}: {}{args}{at}", d.code, d.message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[allow(clippy::panic)]
    fn a_panic_becomes_exit_code_3() {
        assert_eq!(guard(|| panic!("測試用")), EXIT_INTERNAL);
        assert_eq!(guard(|| EXIT_CHECK), EXIT_CHECK);
    }

    #[test]
    fn wildcards_match_one_component_and_stay_fast() {
        let m = |pat: &str, name: &str| {
            wildcard(
                &pat.chars().collect::<Vec<_>>(),
                &name.chars().collect::<Vec<_>>(),
            )
        };
        for (pat, name, want) in [
            ("*.lrc", "あ.lrc", true),
            ("*.lrc", "あ.lrc.txt", false),
            ("a*b*c", "a--b--c", true),
            ("a*b*c", "a--b--", false),
            ("?.lrc", "あ.lrc", true),
            ("?.lrc", ".lrc", false),
            ("*", "", true),
            ("", "", true),
            ("", "a", false),
            ("**", "anything", true),
        ] {
            assert_eq!(m(pat, name), want, "{pat} {name}");
        }
        // 很多個 `*` 又對不上時，不逐種組合試（那樣會久到像停住）
        let began = std::time::Instant::now();
        assert!(!m(&"*a".repeat(40), &("a".repeat(200) + "b")));
        assert!(began.elapsed() < std::time::Duration::from_secs(1));
    }

    #[test]
    fn a_line_head_spec_file_named_kra_gets_a_note() {
        let spec = Found::Builtin(FormatId::Spec);
        let note = |p: &str, to: &Found, ext: &str| extension_note(Path::new(p), to, ext).is_some();
        assert!(note("song.kra", &spec, "lrc"));
        assert!(note("song.KRA", &spec, "lrc"));
        assert!(!note("song.kra", &spec, "kra"));
        assert!(!note("song.lrc", &spec, "lrc"));
        assert!(!note("song.kra", &Found::Builtin(FormatId::A2), "lrc"));
    }

    #[test]
    fn only_a_closed_receiver_is_ignored() {
        use std::io::{Error, ErrorKind};
        assert!(!output_lost(&Error::from(ErrorKind::BrokenPipe)));
        assert!(output_lost(&Error::from(ErrorKind::StorageFull)));
    }
}
