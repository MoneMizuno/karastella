//! 單一執行個體（Windows；Qt 版 `apps/karastella_qt/instance.py` 的 `claim`；dialogs §3.2）。
//!
//! 啟動時先搶：搶到就是唯一的那一個、開始收另一個程式送來的要求；搶不到就把要求（切到前景、開檔…）交給在執行的那一個，
//! 呼叫端結束。名稱（`studio`、`lyrics`）和 Qt 版共用：兩版共用設定資料夾、自動存檔與「執行中」記號，一次只能開一個。

use std::time::Duration;

use karastella_shell::instance::{Message, SendError, Server, send};

/// 交給在執行的那一個時最多等多久。
const WAIT: Duration = Duration::from_secs(2);

/// 搶的結果。
pub enum Claim {
    /// 搶到了：唯一的那一個
    First(Server),
    /// 已經把要求交給在執行的那一個：呼叫端應該結束
    HandedOff,
    /// 沒辦法保證只有一個（名稱被別的程式佔走、系統錯誤）：照常執行，不送東西給不認得的對象
    Alone(String),
}

/// `messages`：搶不到時要交出去的；空的＝切到前景。
#[must_use]
pub fn claim(app: &str, messages: &[Message]) -> Claim {
    let front = [Message::Activate];
    let messages = if messages.is_empty() {
        &front[..]
    } else {
        messages
    };
    for _ in 0..2 {
        match Server::start(app) {
            Ok(Some(s)) => return Claim::First(s),
            Ok(None) => {}
            Err(e) => return Claim::Alone(format!("{e:?}")),
        }
        match messages.iter().try_for_each(|m| send(app, m, WAIT)) {
            Ok(()) => return Claim::HandedOff,
            // 剛好那一個結束了：再搶一次
            Err(SendError::NoServer) => {}
            Err(e) => return Claim::Alone(format!("{e:?}")),
        }
    }
    Claim::Alone("no_server".into())
}

/// 另一個程式啟動 Studio 時放在命令列的要求（`--audio=<音檔>`、`--import-embedded=<音檔>`、`--open-options=<頁>`；
/// Qt 版 `messages.parse_args`）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Request {
    pub audio: Option<String>,
    pub import_embedded: Option<String>,
    pub open_options: Option<String>,
}

impl Request {
    /// 是這三種參數之一就收下、回 true（值是空的當作沒有）。
    pub fn take(&mut self, arg: &str) -> bool {
        for (name, slot) in [
            ("--audio=", &mut self.audio),
            ("--import-embedded=", &mut self.import_embedded),
            ("--open-options=", &mut self.open_options),
        ] {
            if let Some(v) = arg.strip_prefix(name) {
                *slot = (!v.is_empty()).then(|| v.to_string());
                return true;
            }
        }
        false
    }

    /// 要交給 Studio 做的事（`file`：命令列的檔案）。路徑換成絕對路徑。
    #[must_use]
    pub fn messages(&self, file: Option<&std::path::Path>) -> Vec<Message> {
        let full = |p: &str| {
            std::path::absolute(p)
                .map_or_else(|_| p.to_string(), |x| x.to_string_lossy().into_owned())
        };
        let mut out = Vec::new();
        if let Some(f) = file {
            out.push(Message::Open {
                path: full(&f.to_string_lossy()),
                audio: self.audio.as_deref().map(full),
            });
        }
        if let Some(a) = &self.import_embedded {
            out.push(Message::ImportEmbedded(full(a)));
        }
        if let Some(p) = &self.open_options {
            out.push(Message::OpenOptions(p.clone()));
        }
        out
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn the_second_one_hands_its_requests_to_the_first() {
        // 名稱只在這個測試用（管道名稱只收小寫英文字母）
        let name = format!("kttest{}", letters(std::process::id()));
        let Claim::First(server) = claim(&name, &[]) else {
            panic!("第一個要搶得到");
        };
        let want = Message::OpenOptions("audio".into());
        assert!(matches!(
            claim(&name, std::slice::from_ref(&want)),
            Claim::HandedOff
        ));
        assert!(matches!(claim(&name, &[]), Claim::HandedOff));
        let mut got = Vec::new();
        for _ in 0..100 {
            got.extend(server.take());
            if got.len() >= 2 {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(got, [want, Message::Activate]);
        // 第一個結束之後，下一個搶得到
        drop(server);
        assert!(matches!(claim(&name, &[]), Claim::First(_)));
    }

    fn letters(mut n: u32) -> String {
        let mut s = String::new();
        while n > 0 {
            s.push(char::from(b'a' + (n % 26) as u8));
            n /= 26;
        }
        s
    }

    #[test]
    fn requests_on_the_command_line_are_not_file_names() {
        let mut r = Request::default();
        assert!(r.take(r"--audio=C:\m\a.wav") && r.take("--open-options=audio"));
        assert!(r.take("--import-embedded="));
        assert!(!r.take(r"C:\m\--audio.lrc") && !r.take("--seconds"));
        let m = r.messages(Some(std::path::Path::new(r"C:\m\a.lrc")));
        assert_eq!(
            m,
            [
                Message::Open {
                    path: r"C:\m\a.lrc".into(),
                    audio: Some(r"C:\m\a.wav".into())
                },
                Message::OpenOptions("audio".into()),
            ]
        );
        assert!(m.iter().all(Message::valid));
        assert!(Request::default().messages(None).is_empty());
    }
}
