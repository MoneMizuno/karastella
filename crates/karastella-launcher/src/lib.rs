//! 發行版的啟動程式。
//!
//! `Karastella Studio.exe`、`Karastella Lyrics.exe` 是同一份程式碼的兩個執行檔：
//! 1. 清掉會讓別的程式碼載入我們行程的環境變數（`PYTHON*`、`QT_*`、`QML_*`、`QML2_*`；`-I` 只擋 `PYTHON*`）；
//! 2. 只從系統與程式資料夾載 DLL（`SetDefaultDllDirectories`）；
//! 3. 執行 `runtime\python.exe -I -B -X utf8 app\run_<程式>.py --program-dir=<程式資料夾> <原本的參數>`，不開主控台；
//! 4. stderr 讀進記憶體（只留最後一段）；Python 起不來或意外結束時用系統的訊息方塊顯示結束碼與最後幾行。
//!
//! **啟動程式不寫任何檔**（那時記錄檔還不存在），結束碼照 Python 的原樣傳回。

use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub mod adapters;

#[cfg(windows)]
mod win;

/// 哪一個程式。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum App {
    Studio,
    Lyrics,
}

impl App {
    /// 顯示用的名稱（訊息方塊的標題）：只有官方建置（發行流程帶 `KARASTELLA_OFFICIAL_BRAND=1`）是正式名稱，
    /// 其他建置是中性名稱（docs/design/branding.md §2；啟動程式不連核心，在這裡照同一張表）。
    pub fn title(self) -> &'static str {
        let official = matches!(option_env!("KARASTELLA_OFFICIAL_BRAND"), Some("1"));
        match (official, self) {
            (true, App::Studio) => "Karastella Studio",
            (true, App::Lyrics) => "Karastella Lyrics",
            (false, App::Studio) => "Lyric Studio (Unofficial build)",
            (false, App::Lyrics) => "Desktop Lyrics (Unofficial build)",
        }
    }

    /// `app\` 底下的入口。
    pub fn entry(self) -> &'static str {
        match self {
            App::Studio => "run_studio.py",
            App::Lyrics => "run_lyrics.py",
        }
    }

    /// 「執行中」的具名 mutex（安裝程式的 `AppMutex` 用同一個名稱）。
    pub fn mutex(self) -> &'static str {
        match self {
            App::Studio => "Karastella.Studio.Running",
            App::Lyrics => "Karastella.Lyrics.Running",
        }
    }
}

/// 要從子行程的環境拿掉的變數（不分大小寫：Windows 的環境變數名稱不分大小寫）。
pub fn is_unsafe_env(name: &OsStr) -> bool {
    let upper = name.to_string_lossy().to_ascii_uppercase();
    ["PYTHON", "QT_", "QML_", "QML2_"]
        .iter()
        .any(|p| upper.starts_with(p))
}

/// 程式資料夾裡的執行環境與入口。
#[derive(Debug, PartialEq, Eq)]
pub struct Plan {
    pub python: PathBuf,
    pub args: Vec<OsString>,
    pub remove_env: Vec<OsString>,
}

/// 照程式資料夾、目前的環境與命令列參數（不含程式自己）排出要執行的東西。
pub fn plan(
    app: App,
    program_dir: &Path,
    env: impl IntoIterator<Item = (OsString, OsString)>,
    user_args: impl IntoIterator<Item = OsString>,
) -> Plan {
    let mut flag = OsString::from("--program-dir=");
    flag.push(program_dir.as_os_str());
    let mut args: Vec<OsString> = ["-I", "-B", "-X", "utf8"]
        .iter()
        .map(OsString::from)
        .collect();
    args.push(program_dir.join("app").join(app.entry()).into_os_string());
    args.push(flag);
    args.extend(user_args);
    Plan {
        python: program_dir.join("runtime").join("python.exe"),
        args,
        remove_env: env
            .into_iter()
            .map(|(k, _)| k)
            .filter(|k| is_unsafe_env(k))
            .collect(),
    }
}

/// stderr 只留最後這麼多位元組（訊息方塊只顯示最後幾行）。
pub const TAIL_BYTES: usize = 16 * 1024;
/// 訊息方塊最多顯示幾行。
pub const TAIL_LINES: usize = 15;
/// 這麼短的時間內就結束＝「無法啟動」，否則是「意外結束」。
pub const STARTUP: Duration = Duration::from_secs(10);

/// 一直讀到結束，只留最後 `limit` 位元組。
pub fn read_tail(mut r: impl Read, limit: usize) -> Vec<u8> {
    let mut tail = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        match r.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                tail.extend_from_slice(&buf[..n]);
                if tail.len() > limit * 2 {
                    tail.drain(..tail.len() - limit);
                }
            }
        }
    }
    if tail.len() > limit {
        tail.drain(..tail.len() - limit);
    }
    tail
}

/// 最後 `n` 行（空白行不算）。
pub fn last_lines(bytes: &[u8], n: usize) -> String {
    let text = String::from_utf8_lossy(bytes);
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.is_empty())
        .collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

/// 介面語言（訊息方塊用；啟動程式沒有翻譯檔，照系統的介面語言選四種之一）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    ZhHant,
    Ja,
    En,
    Ko,
}

/// 出了什麼事。
#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    /// 執行環境不在（`runtime\python.exe`）或叫不起來。
    NoRuntime { path: PathBuf, os_error: String },
    /// 起來後很快就以非 0 結束。
    Startup { code: i32, tail: String },
    /// 跑了一陣子後以非 0 結束。
    Ended { code: i32, tail: String },
}

/// 訊息方塊的內文。
pub fn message(app: App, lang: Lang, f: &Failure) -> String {
    let name = app.title();
    let (head, detail) = match (f, lang) {
        (Failure::NoRuntime { path, os_error }, Lang::ZhHant) => (
            format!("{name} 無法啟動：找不到或無法執行內建的執行環境。"),
            format!("{}\n{os_error}\n\n請重新安裝。", path.display()),
        ),
        (Failure::NoRuntime { path, os_error }, Lang::Ja) => (
            format!("{name} を起動できません：同梱のランタイムが見つからないか、実行できません。"),
            format!(
                "{}\n{os_error}\n\n再インストールしてください。",
                path.display()
            ),
        ),
        (Failure::NoRuntime { path, os_error }, Lang::En) => (
            format!("{name} could not start: the bundled runtime is missing or cannot run."),
            format!("{}\n{os_error}\n\nPlease reinstall.", path.display()),
        ),
        (Failure::NoRuntime { path, os_error }, Lang::Ko) => (
            format!("{name}을(를) 시작할 수 없습니다: 포함된 런타임이 없거나 실행할 수 없습니다."),
            format!("{}\n{os_error}\n\n다시 설치하십시오.", path.display()),
        ),
        (Failure::Startup { code, tail }, Lang::ZhHant) => (
            format!("{name} 無法啟動（結束碼 {code}）。"),
            tail_or(tail, "（沒有訊息）"),
        ),
        (Failure::Startup { code, tail }, Lang::Ja) => (
            format!("{name} を起動できません（終了コード {code}）。"),
            tail_or(tail, "（メッセージなし）"),
        ),
        (Failure::Startup { code, tail }, Lang::En) => (
            format!("{name} could not start (exit code {code})."),
            tail_or(tail, "(no message)"),
        ),
        (Failure::Startup { code, tail }, Lang::Ko) => (
            format!("{name}을(를) 시작할 수 없습니다(종료 코드 {code})."),
            tail_or(tail, "(메시지 없음)"),
        ),
        (Failure::Ended { code, tail }, Lang::ZhHant) => (
            format!("{name} 意外結束（結束碼 {code}）。"),
            tail_or(tail, "（沒有訊息）"),
        ),
        (Failure::Ended { code, tail }, Lang::Ja) => (
            format!("{name} が予期せず終了しました（終了コード {code}）。"),
            tail_or(tail, "（メッセージなし）"),
        ),
        (Failure::Ended { code, tail }, Lang::En) => (
            format!("{name} quit unexpectedly (exit code {code})."),
            tail_or(tail, "(no message)"),
        ),
        (Failure::Ended { code, tail }, Lang::Ko) => (
            format!("{name}이(가) 예기치 않게 종료되었습니다(종료 코드 {code})."),
            tail_or(tail, "(메시지 없음)"),
        ),
    };
    format!("{head}\n\n{detail}")
}

fn tail_or(tail: &str, empty: &str) -> String {
    if tail.is_empty() {
        empty.to_string()
    } else {
        tail.to_string()
    }
}

/// 子行程結束後怎麼判讀：0 是正常；非 0 照跑了多久分成無法啟動或意外結束。
pub fn judge(code: i32, ran: Duration, tail: &[u8]) -> Option<Failure> {
    if code == 0 {
        return None;
    }
    let tail = last_lines(tail, TAIL_LINES);
    Some(if ran < STARTUP {
        Failure::Startup { code, tail }
    } else {
        Failure::Ended { code, tail }
    })
}

/// 啟動程式的主體：回傳要給作業系統的結束碼。
pub fn run(app: App) -> i32 {
    #[cfg(windows)]
    win::restrict_dll_search();
    // 子行程跑完之前一直拿著（安裝程式據此請你先關掉程式；拿不到也照常啟動）
    #[cfg(windows)]
    let _running = win::Running::hold(app.mutex());

    let Some(program_dir) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
    else {
        return 1;
    };
    let p = plan(
        app,
        &program_dir,
        std::env::vars_os(),
        std::env::args_os().skip(1),
    );
    let mut cmd = Command::new(&p.python);
    cmd.args(&p.args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    for k in &p.remove_env {
        cmd.env_remove(k);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let started = Instant::now();
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            show(
                app,
                &Failure::NoRuntime {
                    path: p.python,
                    os_error: e.to_string(),
                },
            );
            return 1;
        }
    };
    let tail = child
        .stderr
        .take()
        .map(|s| read_tail(s, TAIL_BYTES))
        .unwrap_or_default();
    let code = match child.wait() {
        Ok(status) => status.code().unwrap_or(1),
        Err(_) => 1,
    };
    if let Some(f) = judge(code, started.elapsed(), &tail) {
        show(app, &f);
    }
    code
}

fn show(app: App, f: &Failure) {
    #[cfg(windows)]
    {
        let lang = win::ui_lang();
        win::message_box(app.title(), &message(app, lang, f));
    }
    #[cfg(not(windows))]
    {
        eprintln!("{}", message(app, Lang::En, f));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(s: &str) -> OsString {
        OsString::from(s)
    }

    #[test]
    fn only_the_variables_that_steer_python_and_qt_are_removed() {
        let env = [
            ("PYTHONPATH", "x"),
            ("pythonhome", "x"),
            ("QT_PLUGIN_PATH", "x"),
            ("Qt_Qpa_Platform_Plugin_Path", "x"),
            ("QML_IMPORT_PATH", "x"),
            ("QML2_IMPORT_PATH", "x"),
            ("PATH", "x"),
            ("APPDATA", "x"),
            ("SystemRoot", "x"),
            ("QTDIR", "x"),
        ]
        .map(|(k, v)| (os(k), os(v)));
        let p = plan(App::Studio, Path::new(r"C:\Apps\Kotonoha"), env, []);
        assert_eq!(
            p.remove_env,
            [
                "PYTHONPATH",
                "pythonhome",
                "QT_PLUGIN_PATH",
                "Qt_Qpa_Platform_Plugin_Path",
                "QML_IMPORT_PATH",
                "QML2_IMPORT_PATH"
            ]
            .map(os)
        );
    }

    #[test]
    fn the_runtime_runs_isolated_with_the_program_folder_and_the_user_arguments_unchanged() {
        let dir = Path::new(r"C:\Apps\Kotonoha");
        let p = plan(
            App::Lyrics,
            dir,
            [],
            [os(r"D:\歌\曲.lrc"), os("--program-dir=X")],
        );
        assert_eq!(p.python, dir.join("runtime").join("python.exe"));
        let mut want = ["-I", "-B", "-X", "utf8"].map(os).to_vec();
        want.push(dir.join("app").join("run_lyrics.py").into_os_string());
        want.push(os(r"--program-dir=C:\Apps\Kotonoha"));
        want.push(os(r"D:\歌\曲.lrc"));
        // 使用者自己給的同名參數排在後面、原樣傳下去；入口只認第一個（release/run_*.py）
        want.push(os("--program-dir=X"));
        assert_eq!(p.args, want);
    }

    #[test]
    fn the_tail_keeps_only_the_last_bytes() {
        let data: Vec<u8> = (0..100_000u32).map(|i| (i % 251) as u8).collect();
        let tail = read_tail(&data[..], 1000);
        assert_eq!(tail, &data[data.len() - 1000..]);
        assert_eq!(read_tail(&b"short"[..], 1000), b"short");
    }

    #[test]
    fn the_message_shows_the_last_lines_without_blank_ones() {
        let text = b"one\r\n\r\ntwo\nthree\n\n";
        assert_eq!(last_lines(text, 2), "two\nthree");
        assert_eq!(last_lines(text, 10), "one\ntwo\nthree");
        assert_eq!(last_lines(b"", 3), "");
        // 不是 UTF-8 的位元組也不會讓啟動程式出錯
        assert_eq!(last_lines(b"a\xffb", 1), "a\u{fffd}b");
    }

    #[test]
    fn a_clean_exit_shows_nothing_and_a_failure_says_when_it_happened() {
        assert_eq!(judge(0, Duration::from_secs(1), b"warning"), None);
        assert!(matches!(
            judge(2, Duration::from_secs(1), b"boom"),
            Some(Failure::Startup { code: 2, .. })
        ));
        assert!(matches!(
            judge(-1, Duration::from_secs(600), b""),
            Some(Failure::Ended { code: -1, .. })
        ));
    }

    #[test]
    fn every_language_names_the_program_and_the_exit_code() {
        for lang in [Lang::ZhHant, Lang::Ja, Lang::En, Lang::Ko] {
            let m = message(
                App::Studio,
                lang,
                &Failure::Startup {
                    code: 3,
                    tail: "Traceback".into(),
                },
            );
            assert!(
                m.contains(App::Studio.title()) && m.contains('3') && m.ends_with("Traceback"),
                "{m}"
            );
            let m = message(
                App::Lyrics,
                lang,
                &Failure::Ended {
                    code: 9,
                    tail: String::new(),
                },
            );
            assert!(m.contains(App::Lyrics.title()) && m.contains('9'), "{m}");
            let m = message(
                App::Studio,
                lang,
                &Failure::NoRuntime {
                    path: PathBuf::from("runtime"),
                    os_error: "e".into(),
                },
            );
            assert!(m.contains("runtime"), "{m}");
        }
    }

    #[test]
    #[cfg(windows)]
    fn a_missing_runtime_is_reported_not_panicked() {
        // 把「程式資料夾」指到不存在的地方：spawn 失敗會走 NoRuntime，不會 panic
        let p = plan(
            App::Studio,
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("no-such-folder-7a2")
                .as_path(),
            [],
            [],
        );
        assert!(Command::new(&p.python).args(&p.args).spawn().is_err());
    }
}
