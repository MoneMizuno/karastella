//! 平板上打點。打點的規則全在核心的 `Session`（tap-flow）；
//! 這裡只把文件與游標變成畫面的資料、把輸入交給核心、存檔。平台共用（Windows 上用鍵盤開發與測試，Android 加觸控）。

use std::path::{Path, PathBuf};

use karastella_core::edit::open::{OpenFailure, OpenRequest, open_lyrics};
use karastella_core::edit::selection::{Selection, Station};
use karastella_core::edit::session::{
    ExportChoice, Order, Session, TapMove, TapRefusal, TapTarget,
};
use karastella_core::ir::{Id, Line};
use karastella_core::settings::Settings;
use karastella_view::tapview;
pub use karastella_view::tapview::{
    Band, BandRow, Kind, LineView, Look, RowView, SegView, UnitView, band, band_margin, band_scale,
    band_small, clock_text, unit_time, wrap,
};

/// 打點對象（tap-flow §2.1 的 1～4）。
pub const TARGETS: [TapTarget; 4] = [
    TapTarget::Line,
    TapTarget::Word,
    TapTarget::Reading,
    TapTarget::Kana,
];

/// 打點畫面的狀態。
pub struct Tapper {
    session: Session,
    /// 存檔用的檔名
    name: String,
    /// 自動存檔用的檔名：存過檔之後跟著存好的那一份（下次開的是它；[`Tapper::save`]）
    auto_name: String,
    /// 改了幾次（蓋章、復原、重做）與上次自動存時的次數（暫定 PV-153）
    edits: u64,
    autosaved: u64,
    /// 「這一行重來」之前游標在哪（與當時的改動次數）：緊接著復原時游標回到那裡（復原本身只還原內容，選取會停在清除的範圍尾）
    restart_cursor: Option<(Selection, u64)>,
    /// 歌詞用的字（認得出是不是同一首；[`same_song`]）
    words: Letters,
    /// 自動存檔、存檔寫到哪裡（資料夾名稱 → 檔；[`Tapper::place`]）
    places: std::cell::RefCell<std::collections::BTreeMap<&'static str, PathBuf>>,
    /// 剛才存檔時寫不進去的（代碼；[`Tapper::lost`]）
    lost: std::cell::RefCell<Vec<String>>,
}

/// 自動存檔與歌詞檔的上限（和示範讀歌詞檔相同）。
const AUTOSAVE_MAX_BYTES: u64 = crate::song::LYRICS_MAX_BYTES;

/// 歌詞用了哪些字、各幾個：不看時間，也不看排在哪一行（打到一半的檔，重新讀進來時行的順序、假名行認成讀音還是一行都可能不同）。
type Letters = std::collections::BTreeMap<char, usize>;

fn letters(doc: &karastella_core::ir::Document) -> Letters {
    let mut out = Letters::new();
    let lines = doc.tracks.iter().flat_map(|t| &t.lines);
    let mut add = |s: &str| {
        for c in s.chars().filter(|c| !c.is_whitespace()) {
            *out.entry(c).or_default() += 1;
        }
    };
    for l in lines {
        for w in &l.words {
            add(&w.text);
            for r in &w.readings {
                add(&r.text);
            }
        }
        add(l.singer_prefix.as_deref().unwrap_or_default());
        // 歌詞行也記著原文（帶著時間標籤）：只有原樣寫回的行才看它
        if l.kind == karastella_core::ir::LineKind::Passthrough {
            add(l.raw.as_deref().unwrap_or_default());
        }
    }
    // 只看字；全是數字、符號的歌詞才照那些字元比
    if out.keys().any(|c| c.is_alphabetic()) {
        out.retain(|c, _| c.is_alphabetic());
    }
    out
}

/// 是不是同一首：一樣的字佔兩邊較多那一份的九成五以上（同名的別首歌差得遠）。兩邊都沒有字時分不出來，當作不是。
fn same_song(a: &Letters, b: &Letters) -> bool {
    let all = |x: &Letters| x.values().sum::<usize>();
    let both: usize = a
        .iter()
        .map(|(c, n)| b.get(c).map_or(0, |m| *n.min(m)))
        .sum();
    let most = all(a).max(all(b));
    most > 0 && both * 100 >= most * 95
}

/// `<dir>/<sub>/` 裡這首歌用的檔，與它現在的內容（還沒有時 None）。檔名相同、歌詞不同的是別首歌（每張專輯都有「01.lrc」）：
/// 改用「01 (2).lrc」…，不接著別首的進度、也不蓋掉它。九十九個都是別首歌時 None。
/// 每一個同名的檔都要開來比，不在打點途中反覆叫（[`Tapper::place`] 記住找到的）。
fn slot(dir: &Path, sub: &str, name: &str, words: &Letters) -> Option<(PathBuf, Option<Vec<u8>>)> {
    let at = dir.join(sub);
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => name.split_at(i),
        _ => (name, ""),
    };
    let sandbox = karastella_core::sandbox::Sandbox::open(dir, &Default::default()).ok();
    // 前面的可能已經刪掉了（「重來」）：先找完有沒有同一首的，都沒有才用第一個空位
    let mut free = None;
    for k in 1..=99 {
        let p = at.join(if k == 1 {
            name.to_string()
        } else {
            format!("{stem} ({k}){ext}")
        });
        match std::fs::symlink_metadata(&p) {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                free.get_or_insert(p);
                continue;
            }
            // 看不到有沒有：當作有人用了
            Err(_) => continue,
        }
        let bytes = sandbox
            .as_ref()
            .and_then(|s| s.read(&p, AUTOSAVE_MAX_BYTES).ok());
        if let Some(b) = bytes
            && let Ok(t) = Tapper::open(b.clone(), ext.trim_start_matches('.'), name)
            && same_song(&t.words, words)
        {
            return Some((p, Some(b)));
        }
    }
    free.map(|p| (p, None))
}

fn settings() -> Settings {
    Settings::default()
}

/// 翻一句（情境 TapTablet；`src/tr_extra.rs`）。
fn t(src: &str) -> String {
    crate::tc("TapTablet", "", src)
}

/// 翻一句再填參數（`{0}`、`{1}`…）。
fn tf(src: &str, args: &[&str]) -> String {
    crate::tf("TapTablet", src, args)
}

/// 毫秒寫成 `mm:ss.cc`（狀態列用；四捨五入到 10 ms，和 LRC 寫出來的一樣）。
pub fn time_text(ms: i64) -> String {
    let ms = (ms.max(0) + 5) / 10 * 10;
    format!(
        "{:02}:{:02}.{:02}",
        ms / 60_000,
        ms / 1000 % 60,
        ms % 1000 / 10
    )
}

impl Tapper {
    /// 開歌詞（照核心的開檔：偵測格式、讀、自動分軌），進入打點模式（逐字、有行尾一站；tap-flow §2.1）。
    pub fn open(bytes: Vec<u8>, ext: &str, name: &str) -> Result<Tapper, String> {
        let req = OpenRequest {
            bytes: bytes.clone(),
            file_name: Some(name.to_string()),
            ext: ext.to_string(),
            format: None,
            encoding: None,
            remembered: false,
            plugin_options: Vec::new(),
        };
        // 外掛格式也開得了（播放器開得了的，打點也要開得了）
        let opened = crate::ext::with_host(|host| open_lyrics(host, &settings(), &req)).map_err(
            |e| match e {
                _ if crate::ext::missed() => {
                    crate::tc("Document", "", "擴充外掛仍在準備中，請稍候再開啟一次。")
                }
                OpenFailure::Unknown(ds) => {
                    let none = std::collections::BTreeMap::new();
                    ds.first().map_or_else(
                        || crate::codes::code_text("format.unknown", &none),
                        |d| crate::codes::code_text(&d.code, &d.args),
                    )
                }
                OpenFailure::Read(e) => tf(
                    "無法開啟：{0}",
                    &[&crate::codes::code_text(&e.code, &e.args)],
                ),
                OpenFailure::Unavailable { format, .. } => tf("無法開啟：{0}", &[&format]),
            },
        )?;
        let mut session = Session::from_opened(opened, bytes);
        // 讀音一份一站（和 Studio 的設定 timing.kana_whole_reading 的預設一樣開著）
        session.tap_set_whole_readings(true);
        session
            .tap_enter(TapTarget::Word, true)
            .map_err(|e| refusal_text(&e))?;
        Ok(Tapper {
            words: letters(session.document()),
            places: Default::default(),
            lost: Default::default(),
            session,
            name: name.to_string(),
            auto_name: name.to_string(),
            edits: 0,
            autosaved: 0,
            restart_cursor: None,
        })
    }

    pub fn document(&self) -> &karastella_core::ir::Document {
        self.session.document()
    }

    /// 目前的打點對象（0～3）。
    pub fn target(&self) -> usize {
        self.session
            .tap()
            .and_then(|t| TARGETS.iter().position(|x| *x == t.target))
            .unwrap_or(1)
    }

    /// 畫面資料：游標所在那條軌的每一行（有單位的行），與游標所在行的索引。
    pub fn view(&self) -> (Vec<LineView>, usize) {
        tapview::lines(&self.session)
    }

    /// 游標那一站的說明（狀態列；tap-flow §7 的「將覆寫」）。
    pub fn hint(&self) -> String {
        hint_with(&self.session, time_text)
    }

    /// 蓋章（`eff`：有效時間；`advance`：播放中或寬限時間內）。回傳狀態列的說明。
    pub fn stamp(&mut self, eff: i64, advance: bool) -> String {
        let (msg, changed) = stamp_on(&mut self.session, eff, advance);
        if changed {
            self.edits += 1;
        }
        msg
    }

    /// 換打點對象（0～3）。
    pub fn set_target(&mut self, k: usize) -> String {
        let Some(t) = TARGETS.get(k) else {
            return String::new();
        };
        match self.session.tap_set_target(*t) {
            Ok(_) => self.hint(),
            Err(e) => refusal_text(&e),
        }
    }

    /// 換下一個打點對象；這首歌不能用的（沒有讀音時的讀音、假名）跳過。
    pub fn cycle_target(&mut self) -> String {
        let before = self.target();
        for k in 1..TARGETS.len() {
            let said = self.set_target((before + k) % TARGETS.len());
            if self.target() != before {
                return said;
            }
        }
        self.hint()
    }

    /// 移游標。
    pub fn step(&mut self, dir: TapMove) -> String {
        match self.session.tap_move(dir) {
            Ok(_) => self.hint(),
            Err(e) => refusal_text(&e),
        }
    }

    /// 點了畫面上第 `line` 行（畫面的索引）第 `unit` 個單位：游標移過去（不蓋章）。
    pub fn click(&mut self, line: usize, unit: usize) -> String {
        let Some((track, line)) = tapview::line_at(&self.session, line) else {
            return String::new();
        };
        let sel = Selection::at(track, line, Station::Unit(unit));
        match self.session.tap_click(sel) {
            Ok(_) => self.hint(),
            Err(e) => refusal_text(&e),
        }
    }

    /// 「這一行重來」（quick-tap.md §1）：清掉畫面上第 `line` 行的時間（行頭、各單位、行尾，一步復原），游標回到那一行的
    /// 第一個單位。使用者明確按下才做（既有時間標籤是刻意編的，不會自動清）。回狀態列的字。
    pub fn restart_line(&mut self, line: usize) -> String {
        let Some((track, line)) = tapview::line_at(&self.session, line) else {
            return String::new();
        };
        let before = self.session.selection();
        match tapview::restart_line(&mut self.session, track, line) {
            Ok((_, true)) => {
                self.edits += 1;
                self.restart_cursor = Some((before, self.edits));
                tf("已清除這一行的時間（可復原）：{0}", &[&self.hint()])
            }
            Ok((_, false)) => self.hint(),
            Err(e) => refusal_text(&e),
        }
    }

    /// 「循環目前行」的那一行（tap-flow §2.4）：（行 id, 有效開始, 有效結束〔None＝到曲尾〕, 第幾行）。
    pub fn loop_span(
        &self,
        duration_ms: Option<i64>,
    ) -> Result<(Id, i64, Option<i64>, usize), String> {
        let (t, l, a, b) = self
            .session
            .line_loop_span(duration_ms)
            .map_err(|e| match e {
                karastella_core::edit::session::LoopRefusal::NoStart => {
                    t("這一行的行頭尚無時間，無法循環（請先打行頭）")
                }
                _ => t("未選取可循環的行"),
            })?;
        let n = self
            .document()
            .tracks
            .iter()
            .find(|x| x.id == t)
            .and_then(|x| x.lines.iter().position(|x| x.id == l))
            .map_or(0, |i| i + 1);
        Ok((l, a, b, n))
    }

    /// 循環繞回之後（tap-flow §2.1、PV-2）：游標還在那一行（或已到最後）就回到那一行的第一站；已經移出那一行就不動。
    /// `start`：那一行的有效開始。回傳有沒有移。
    pub fn rewind_line(&mut self, line: Id, start: i64) -> bool {
        let at_end = self.session.tap().is_some_and(|t| t.at_end);
        let here = self
            .session
            .selection()
            .line
            .is_some_and(|(_, l)| l == line);
        if !(here || at_end) {
            return false;
        }
        self.session.tap_after(start).is_ok()
    }

    pub fn undo(&mut self) -> String {
        // 緊接在「這一行重來」之後的復原：游標回到按之前的位置
        let back = self
            .restart_cursor
            .take()
            .filter(|(_, n)| *n == self.edits)
            .map(|(s, _)| s);
        match self.session.undo() {
            Some(_) => {
                if let Some(sel) = back {
                    let _ = self.session.tap_click(sel);
                }
                self.edits += 1;
                tf("已復原。{0}", &[&self.hint()])
            }
            None => t("沒有可復原的動作"),
        }
    }

    pub fn redo(&mut self) -> String {
        match self.session.redo() {
            Some(_) => {
                self.edits += 1;
                tf("已重做。{0}", &[&self.hint()])
            }
            None => t("沒有可重做的動作"),
        }
    }

    /// 分享用的文字：照讀進來的格式寫出、一律 UTF-8 不帶 BOM（回傳檔名與內容；暫定 PV-151）。
    pub fn export_text(&self) -> Result<(String, String), String> {
        let to = self.session.export_format();
        let choice = ExportChoice {
            encoding: karastella_core::encoding::parse_label("utf-8"),
            bom: Some(false),
            ..ExportChoice::default()
        };
        let (out, _) =
            crate::ext::with_host(|host| self.session.export(host, &settings(), &to, &choice))
                .map_err(|e| tf("無法寫出：{0}", &[&e.message]))?;
        let main = out
            .files
            .into_iter()
            .find(|f| f.suffix.is_none())
            .ok_or_else(|| t("無法寫出：沒有主檔"))?;
        let text = String::from_utf8(main.bytes).map_err(|_| t("寫出來的不是 UTF-8"))?;
        Ok((self.name.clone(), text))
    }

    /// 存檔：照讀進來的格式寫到 `<dir>/saved/<檔名>`（經核心的沙箱閘門；原檔不動；暫定 PV-150）。
    ///
    /// 同名的別首歌存成「01 (2).lrc」時，下次開的就是那一份：之後的自動存檔改用它的名稱，不然找不到、進度接不起來。
    pub fn save(&mut self, dir: &Path) -> Result<PathBuf, String> {
        let p = self.write_in(dir, "saved")?;
        let saved = p
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        if !saved.is_empty() && saved != self.auto_name {
            // 到這裡為止的進度都存進去了：叫別的名稱的那一份不留，留著的話開原檔時會接到舊的進度
            if self.read_autosave(dir).is_some_and(|(f, _)| f != saved) {
                let _ = self.drop_autosave(dir);
            }
            self.places.borrow_mut().remove("autosave");
            self.auto_name = saved;
        }
        Ok(p)
    }

    /// 開了之後打過點、改過。
    pub fn edited(&self) -> bool {
        self.edits > 0
    }

    /// 剛才存的檔裡寫不進去的（「（會失去：…）」，和編輯器匯出後的說法一樣）；都寫得進去時是空的。
    pub fn lost(&self) -> String {
        let of = self.lost.borrow();
        if of.is_empty() {
            return String::new();
        }
        let names: Vec<String> = of.iter().map(|c| crate::codes::code_label(c)).collect();
        crate::tf(
            "Export",
            "（會失去：{0}）",
            &[&names.join(&crate::tc("LyricsTable", "", "、"))],
        )
    }

    /// 存檔用的檔名。
    pub fn name(&self) -> &str {
        &self.name
    }

    /// 自動存（暫定 PV-153）：上次自動存之後有改過才寫 `<dir>/autosave/<檔名>`；回傳寫了的路徑（沒改過時 None）。
    /// 同名的別首歌各存各的（[`slot`]）。
    pub fn autosave(&mut self, dir: &Path) -> Result<Option<PathBuf>, String> {
        if self.edits == self.autosaved {
            return Ok(None);
        }
        let p = self.write_in(dir, "autosave")?;
        self.autosaved = self.edits;
        Ok(Some(p))
    }

    /// 這首自動存的內容（檔名, 內容；沒有、讀不到或同名的是別首歌時 None）。
    pub fn read_autosave(&self, dir: &Path) -> Option<(String, Vec<u8>)> {
        let (path, bytes) = slot(dir, "autosave", &self.auto_name, &self.words)?;
        Some((path.file_name()?.to_string_lossy().into_owned(), bytes?))
    }

    /// 刪掉這首自動存的內容（「重來」；沙箱的具名刪除，只刪 `autosave/` 底下的那一個檔）。沒有時什麼都不做。
    pub fn drop_autosave(&self, dir: &Path) -> Result<(), String> {
        let Some((file, _)) = self.read_autosave(dir) else {
            return Ok(());
        };
        let sandbox = karastella_core::sandbox::Sandbox::open(dir, &Default::default())
            .map_err(|e| tf("無法開啟資料夾：{0}", &[e.code]))?;
        sandbox
            .remove(&karastella_core::sandbox::RemoveOp::AutosaveFile(
                PathBuf::from(file),
            ))
            .map_err(|e| e.code.to_string())
    }

    /// 這首歌在 `<dir>/<sub>/` 裡寫到哪個檔：找過一次就記住，換了資料夾、那個檔不見了才重找。
    fn place(&self, dir: &Path, sub: &'static str) -> Result<PathBuf, String> {
        let known = self.places.borrow().get(sub).cloned();
        if let Some(p) = known
            && p.parent() == Some(dir.join(sub).as_path())
            && std::fs::symlink_metadata(&p).is_ok()
        {
            return Ok(p);
        }
        let name = if sub == "autosave" {
            &self.auto_name
        } else {
            &self.name
        };
        let Some((p, _)) = slot(dir, sub, name, &self.words) else {
            let path = dir.join(sub).join(name).display().to_string();
            let args = [(
                "path".to_string(),
                karastella_core::diag::ArgValue::Str(path),
            )];
            return Err(crate::codes::code_text("io.write_failed", &args.into()));
        };
        self.places.borrow_mut().insert(sub, p.clone());
        Ok(p)
    }

    /// 照讀進來的格式寫到 `<dir>/<sub>/<檔名>`（同名的別首歌各存各的，[`slot`]）。
    fn write_in(&self, dir: &Path, sub: &'static str) -> Result<PathBuf, String> {
        let to = self.session.export_format();
        let (out, _) = crate::ext::with_host(|host| {
            self.session
                .export(host, &settings(), &to, &ExportChoice::default())
        })
        .map_err(|e| tf("無法寫出：{0}", &[&e.message]))?;
        if sub == "saved" {
            // 打點畫面打得出來、檔裡卻寫不進去的時間。這三種格式寫得了逐字時間，列的只是行首、行尾的空白單位
            let timed = matches!(to.as_str(), "a2" | "dot" | "spec");
            let codes = out.losses.iter().map(|l| l.code.as_str());
            *self.lost.borrow_mut() = codes
                .filter(|c| match *c {
                    "loss.line_end" | "loss.word_end" | "loss.reading_time" => true,
                    "loss.word_time" => !timed,
                    _ => false,
                })
                .map(str::to_owned)
                .collect();
        }
        let main = out
            .files
            .into_iter()
            .find(|f| f.suffix.is_none())
            .ok_or_else(|| t("無法寫出：沒有主檔"))?;
        let sandbox = karastella_core::sandbox::Sandbox::open(dir, &Default::default())
            .map_err(|e| tf("無法開啟資料夾：{0}", &[e.code]))?;
        let saved = dir.join(sub);
        sandbox
            .create_dir_all(&saved)
            .map_err(|e| tf("無法建立 {0}/：{1}", &[sub, e.code]))?;
        let path = self.place(dir, sub)?;
        sandbox
            .write_atomic(&path, &main.bytes)
            .map_err(|e| tf("無法儲存：{0}", &[e.code]))?;
        Ok(path)
    }
}

/// 編輯器裡游標那一站的說明（狀態列；tap-flow §7 的「將覆寫」）。平板的打點畫面用 [`Tapper::hint`]。
pub fn hint_of(session: &Session) -> String {
    hint_with(session, crate::studio_table::time_text)
}

/// `time`：時間怎麼寫（編輯器寫到毫秒，和歌詞表一樣；平板的打點畫面寫到百分之一秒，和它的單位一樣）。
fn hint_with(session: &Session, time: fn(i64) -> String) -> String {
    if session.tap().is_some_and(|t| t.at_end) {
        return t("已到最後（按 Ctrl+← 或點選一個字可返回）");
    }
    let place = place_in(session, session.selection());
    let Some(i) = session.tap_info() else {
        return tf("{0}：尚無時間", &[&place]);
    };
    // 照全假名打點：讀音與一起寫的單位各有各的原時間（tap-flow §7）
    let mut old: Vec<String> = [i.existing, i.coupled_existing]
        .into_iter()
        .flatten()
        .map(time)
        .collect();
    old.dedup();
    if old.is_empty() {
        return if i.no_reading {
            crate::tc("Tapping", "", "{0}：這個單位沒有讀音，只寫原文的開始。")
                .replace("{0}", &place)
        } else {
            tf("{0}：尚無時間", &[&place])
        };
    }
    let tt = |s: &str| crate::tc("Tapping", "", s);
    let mut text = tt("將覆寫：{0}（原 {1}）")
        .replace("{0}", &place)
        .replace("{1}", &old.join(&crate::tc("LyricsTable", "", "、")));
    if i.no_reading {
        text += &tt("；這個單位沒有讀音，只寫原文的開始");
    }
    let kana = matches!(i.at.station, Station::Kana(_));
    match (i.coupled, i.with_head) {
        (Some(Station::Head), _) | (_, true) => text += &tt("；連同行頭"),
        // 照全假名打點時連同的單位已經寫在位置裡
        (Some(_), _) if !kana => text += &tt("；連同第一個單位"),
        _ => {}
    }
    text
}

/// 同 [`place_of`]；讀音的站寫出那一段讀音，照全假名打點時加上一起寫的單位（tap-flow §7；Qt 版 tapping.py 的 `_where`）。
#[must_use]
pub fn place_in(session: &Session, sel: Selection) -> String {
    let tt = |s: &str| crate::tc("Tapping", "", s);
    let found = sel.line.and_then(|(t, l)| {
        let v = session.row_of(t, l).and_then(|r| session.row_view(r))?;
        let n = crate::studio_table::row_of(&v, None).number.to_string();
        // 主歌詞以外的行，行號已經寫成「〈軌名〉 #n」
        let other = v.label.is_some();
        let line = if other {
            n
        } else {
            crate::tc("Editing", "", "第 {0} 行").replace("{0}", &n)
        };
        match sel.station {
            Station::Head if other => Some(line + &tt("的行頭")),
            Station::End | Station::KanaEnd if other => Some(line + &tt("的行尾")),
            Station::ReadingEnd if other => Some(line + &tt("的假名行行尾")),
            Station::Unit(k) if other => {
                let text = v.units.get(k).map_or("", |u| u.text.as_str());
                let unit = crate::tc("Tidy", "", "第 {0} 個單位「{1}」")
                    .replace("{0}", &(k + 1).to_string())
                    .replace("{1}", text);
                Some(format!("{line} {unit}"))
            }
            Station::Kana(k) => {
                let (list, _) = session.kana_stations(t, l)?;
                let (_, text, _, unit) = list.get(k)?;
                let mut out = line + &tt("的讀音「{0}」").replace("{0}", text);
                if let Some(u) = unit {
                    out += &tt("（連同第 {0} 個單位）").replace("{0}", &(u + 1).to_string());
                }
                Some(out)
            }
            Station::Reading(k) => {
                let (list, _) = session.reading_stations(t, l)?;
                Some(line + &tt("的讀音「{0}」").replace("{0}", &list.get(k)?.1))
            }
            _ => None,
        }
    });
    found.unwrap_or_else(|| place_of(session.document(), sel))
}

/// 「第 n 行第 k 個單位」之類的位置說明。
#[must_use]
pub fn place_of(doc: &karastella_core::ir::Document, sel: Selection) -> String {
    let Some((t, l)) = sel.line else {
        return String::new();
    };
    let Some(track) = doc.tracks.iter().find(|x| x.id == t) else {
        return String::new();
    };
    let Some(i) = track.lines.iter().position(|x| x.id == l) else {
        return String::new();
    };
    let line = &track.lines[i];
    let n = (i + 1).to_string();
    match sel.station {
        Station::Head => tf("第 {0} 行行頭", &[&n]),
        Station::Unit(k) => tf(
            "第 {0} 行第 {1} 個單位「{2}」",
            &[&n, &(k + 1).to_string(), unit_text(line, k)],
        ),
        Station::End => tf("第 {0} 行行尾", &[&n]),
        Station::Reading(k) | Station::Kana(k) => {
            tf("第 {0} 行假名第 {1} 站", &[&n, &(k + 1).to_string()])
        }
        Station::ReadingEnd | Station::KanaEnd => tf("第 {0} 行假名行尾", &[&n]),
    }
}

/// 平板的打點畫面蓋章（`eff`：有效時間；`advance`：播放中或寬限時間內）。回傳（狀態列的說明, 有沒有改到）。
pub fn stamp_on(session: &mut Session, eff: i64, advance: bool) -> (String, bool) {
    let r = session.tap_stamp(eff, advance);
    stamped_message(session, r, time_text)
}

/// 編輯器蓋章（`split`＝邊打點邊切），連同結果一起回（畫面要標蓋在哪一站、有沒有比前一站早）；不能蓋時 None。
pub fn stamp_with(
    session: &mut Session,
    eff: i64,
    advance: bool,
    split: bool,
) -> (String, Option<karastella_core::edit::session::Stamped>) {
    let r = if split {
        session.tap_split_stamp(eff, advance)
    } else {
        session.tap_stamp(eff, advance)
    };
    let st = r.as_ref().ok().map(|x| x.1);
    let msg = stamped_message(session, r, crate::studio_table::time_text).0;
    (msg, st)
}

/// 照全假名打點時讀音超出親文字的範圍（tap-flow §2.7、§7；Qt 版同一句）。
pub const READING_OUT: &str = "⚠ 此段讀音早於親文字（或晚於下一個標籤），寫成 @Ruby 時將受限制。";

/// 蓋章的結果 → 狀態列的字與「有沒有改」（[`stamp_on`]、[`stamp_with`] 共用）。
fn stamped_message(
    session: &Session,
    r: Result<
        (
            karastella_core::edit::session::ChangeSet,
            karastella_core::edit::session::Stamped,
        ),
        TapRefusal,
    >,
    time: fn(i64) -> String,
) -> (String, bool) {
    match r {
        Ok((_, s)) => {
            let mut msg = tf(
                "蓋章：{0} → {1}",
                &[&place_in(session, s.at), &time(s.value)],
            );
            if s.unchanged {
                msg.push_str(&t("（與原本相同）"));
            } else if s.overwrote {
                msg.push_str(&t("（覆寫）"));
            }
            match s.order {
                Order::Reverse => msg.push_str(&t("；比前一站早（時間逆序）")),
                Order::ZeroGap => msg.push_str(&t("；和前一站同時間")),
                Order::Ok if s.reading_out => {
                    msg.push('　');
                    msg.push_str(&crate::tc("Tapping", "", READING_OUT));
                }
                Order::Ok => {}
            }
            if s.reached_end {
                msg.push_str(&t("；已到最後"));
            }
            (msg, !s.unchanged)
        }
        Err(e) => (refusal_text(&e), false),
    }
}

fn unit_text(line: &Line, k: usize) -> &str {
    line.words.get(k).map_or("", |w| w.text.as_str())
}

/// 核心不做的原因（狀態列）。
pub fn refusal_text(e: &TapRefusal) -> String {
    let tt = |s: &str| crate::tc("Tapping", "", s);
    match e {
        TapRefusal::Off => tt("打點模式未開啟。"),
        TapRefusal::NoStations => tt("此文件沒有可打點的行。"),
        TapRefusal::NotStation => tt("翻譯、羅馬字軌的行不打點。"),
        TapRefusal::NotReadingLine => {
            tt("這一行的假名行與主行共用時間，無法打讀音行（僅假名行時間獨立的行可以）。")
        }
        TapRefusal::AtEnd => t("已到最後（按 Ctrl+← 或點選一個字可返回）"),
        TapRefusal::Time(karastella_core::edit::actions::Refusal::NegativeAfterOffset) => {
            // 狀態列不畫「⚠」：字型不一定有
            crate::tc("Tapping", "", "⚠ 扣除全曲偏移後為負值，本次未蓋章。")
                .trim_start_matches('⚠')
                .trim_start()
                .to_string()
        }
        TapRefusal::Time(r) => crate::studio_table::edit_refusal_text(*r),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::disallowed_methods)]
mod tests {
    use super::*;

    /// 測試的暫存資料夾：工作區的 target/tmp/ 底下。
    fn fresh(name: &str) -> PathBuf {
        let p = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("target")
            .join("tmp")
            .join("tapper")
            .join(name);
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    const LRC: &[u8] = "[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>\n[00:03.00]<00:03.00>う<00:03.50>え<00:04.00>\n".as_bytes();

    fn tapper() -> Tapper {
        Tapper::open(LRC.to_vec(), "lrc", "t.lrc").unwrap()
    }

    #[test]
    fn restart_line_clears_that_line_in_one_undo_step() {
        let mut t = tapper();
        t.click(0, 1);
        let before = t.document().clone();
        t.restart_line(0);
        let (lines, cur) = t.view();
        assert_eq!(cur, 0);
        assert!(
            lines[0].units.iter().all(|u| !u.timed),
            "第一行的時間都清掉"
        );
        assert!(lines[1].units.iter().all(|u| u.timed), "別行不動");
        assert!(lines[0].units[0].cursor, "游標回到行頭的第一個單位");
        t.undo();
        assert_eq!(t.document().tracks, before.tracks, "一步復原回原樣");
        let (lines, _) = t.view();
        assert!(
            lines[0].units[1].cursor,
            "復原後游標回到按之前的位置（第 2 個單位）"
        );
    }

    #[test]
    fn opens_in_word_mode_with_the_cursor_on_the_first_unit() {
        let t = tapper();
        assert_eq!(t.target(), 1);
        let (lines, cur) = t.view();
        assert_eq!(lines.len(), 2);
        assert_eq!(cur, 0);
        assert!(lines[0].units[0].cursor);
        assert!(lines[0].units.iter().all(|u| u.timed));
        assert!(t.hint().starts_with("將覆寫：") && t.hint().contains("（原 00:01.00"));
    }

    /// 只有行頭時間的檔：第一個單位下面寫著行頭的時間，狀態列也要說會覆寫它。
    #[test]
    fn a_line_with_only_a_head_time_says_it_will_be_overwritten() {
        let t = Tapper::open("[00:03.00]あお\n".into(), "lrc", "t.lrc").unwrap();
        assert_eq!(t.view().0[0].units[0].time, Some(3_000));
        let hint = t.hint();
        assert!(
            hint.contains("（原 00:03.00") && hint.ends_with("；連同行頭"),
            "{hint}"
        );
    }

    /// 有全曲偏移的檔：歌詞帶上的時間和狀態列一樣，都是聽到的時間。
    #[test]
    fn the_band_and_the_hint_agree_when_there_is_an_offset() {
        let lrc = "[offset:500]\n[00:03.00]<00:03.00>あ<00:03.50>お\n";
        let t = Tapper::open(lrc.into(), "lrc", "t.lrc").unwrap();
        let line = &t.view().0[0];
        let shown = line.units[0].time.unwrap();
        assert_ne!(shown, 3_000, "偏移要算進去");
        assert_eq!(line.start, Some(shown));
        assert!(t.hint().contains(&unit_time(shown)), "{}", t.hint());
    }

    #[test]
    fn stamping_moves_on_and_undo_comes_back() {
        let mut t = tapper();
        let msg = t.stamp(1_200, true);
        assert!(msg.contains("第 1 行第 1 個單位"), "{msg}");
        assert!(msg.contains("00:01.20"), "{msg}");
        let (lines, _) = t.view();
        assert!(lines[0].units[1].cursor);
        // 待命（不前進）：游標不動
        t.stamp(1_600, false);
        assert!(t.view().0[0].units[1].cursor);
        // 復原兩步，游標回到第一個單位
        t.undo();
        t.undo();
        assert!(t.view().0[0].units[0].cursor);
        assert!(t.hint().contains("00:01.00"));
    }

    #[test]
    fn earlier_than_the_previous_station_is_stamped_and_flagged() {
        let mut t = tapper();
        t.stamp(1_200, true);
        let msg = t.stamp(1_100, true);
        assert!(msg.contains("時間逆序"), "{msg}");
    }

    #[test]
    fn clicking_a_unit_moves_the_cursor_without_stamping() {
        let mut t = tapper();
        t.click(1, 1);
        let (lines, cur) = t.view();
        assert_eq!(cur, 1);
        assert!(lines[1].units[1].cursor);
        assert!(t.hint().contains("第 2 行第 2 個單位「え」"));
    }

    #[test]
    fn kana_target_frames_the_reading_and_then_a_bare_unit() {
        // 讀音沒分段（一份一站）：假名打點時框住整份讀音；蓋完移到沒有讀音的「の」時框那個單位
        let lrc = "@Ruby1=春,はる\n[00:01.00]<00:01.00>春<00:01.50>の<00:02.00>\n".as_bytes();
        let mut t = Tapper::open(lrc.to_vec(), "lrc", "k.lrc").unwrap();
        let (lines, _) = t.view();
        assert_eq!(lines[0].units[0].ruby.len(), 1, "{:?}", lines[0].units[0]);
        assert_eq!(lines[0].units[0].ruby[0].text, "はる");
        t.set_target(3);
        let (lines, _) = t.view();
        let u = &lines[0].units[0];
        assert!(!u.cursor && u.ruby[0].cursor, "{u:?}");
        t.stamp(1_100, true);
        let (lines, _) = t.view();
        assert!(!lines[0].units[0].ruby[0].cursor);
        assert!(lines[0].units[1].cursor, "{:?}", lines[0].units[1]);
    }

    #[test]
    fn long_lines_wrap_and_keep_where_each_row_starts() {
        let lrc = "[00:01.00]<00:01.00>あ<00:01.10>い<00:01.20>う<00:01.30>え<00:01.40>お<00:01.50>か<00:01.60>\n[00:02.00]<00:02.00>き<00:02.50>\n".as_bytes();
        let mut t = Tapper::open(lrc.to_vec(), "lrc", "w.lrc").unwrap();
        t.click(0, 4);
        let (lines, _) = t.view();
        // 一個假名約 42 px：可用 130 px 一列放 3 個
        let (rows, cur) = wrap(lines, 130.0);
        assert_eq!(rows.len(), 3);
        assert_eq!(
            (rows[0].line, rows[0].first, rows[0].units.len()),
            (0, 0, 3)
        );
        assert_eq!(
            (rows[1].line, rows[1].first, rows[1].units.len()),
            (0, 3, 3)
        );
        assert!(rows[0].first_row && !rows[0].last_row && rows[1].last_row);
        assert_eq!(rows[2].line, 1);
        // 游標（第 5 個單位）在第 2 列
        assert_eq!(cur, Some(1));
        assert!(rows[1].units[1].cursor);
        // 很寬時不切
        let (rows, _) = wrap(t.view().0, 2_000.0);
        assert_eq!(rows.len(), 2);
    }

    #[test]
    fn looping_a_line_and_coming_back_to_its_first_station() {
        let mut t = tapper();
        let (line, a, b, n) = t.loop_span(Some(10_000)).unwrap();
        assert_eq!((a, b, n), (1_000, Some(2_000), 1));
        t.stamp(1_100, true);
        t.stamp(1_600, true);
        assert!(t.view().0[0].end_cursor);
        // 繞回：回到這一行的第一站
        assert!(t.rewind_line(line, a));
        assert!(t.view().0[0].units[0].cursor);
        // 移到別行之後就不動
        t.click(1, 0);
        assert!(!t.rewind_line(line, a));
        assert!(t.view().0[1].units[0].cursor);
    }

    /// 編輯器的說明和歌詞表一樣：寫到毫秒；主歌詞以外的行寫出是哪一軌（行號各軌自己算）。
    #[test]
    fn the_studio_names_the_track_and_keeps_milliseconds() {
        use karastella_core::edit::session::{MoveTarget, TrackSpec};
        use karastella_core::ir::TrackRole;
        let mut t = Tapper::open(
            "[00:01.005]<00:01.005>あ<00:01.500>い<00:02.000>\n[00:03.000]<00:03.000>う<00:03.500>え<00:04.000>\n".into(),
            "lrc",
            "t.lrc",
        )
        .unwrap();
        assert!(hint_of(&t.session).contains("（原 00:01.005）"));
        assert!(t.hint().contains("（原 00:01.01）"), "平板照它的單位");
        let s = &mut t.session;
        let (sim, _) = s
            .add_track(&TrackSpec {
                role: TrackRole::Simultaneous,
                name: None,
                lang: None,
                scheme: None,
                default_part: None,
                order: None,
            })
            .unwrap();
        let (main, second) = {
            let m = s.document().main_track().unwrap();
            (m.id, m.lines[1].id)
        };
        s.select(Selection::at(main, second, Station::Head));
        let plan = s.move_plan(&MoveTarget::Track(sim), &[]).unwrap();
        s.move_commit(plan.revision).unwrap();
        let label = crate::studio_table::line_label(s, second);
        assert!(label.starts_with('〈') && label.ends_with("#1"), "{label}");
        for (station, want) in [
            (Station::Head, "的行頭"),
            (Station::Unit(1), " 第 2 個單位「え」"),
            (Station::End, "的行尾"),
        ] {
            let got = place_in(s, Selection::at(sim, second, station));
            assert_eq!(got, format!("{label}{want}"));
        }
    }

    #[test]
    fn autosave_writes_only_after_a_change_and_can_be_dropped() {
        let dir = fresh("autosave");
        let mut t = tapper();
        assert_eq!(t.autosave(&dir).unwrap(), None);
        t.stamp(1_230, true);
        let p = t.autosave(&dir).unwrap().unwrap();
        assert!(p.ends_with("autosave/t.lrc") || p.ends_with("autosave\\t.lrc"));
        // 沒有再改：不寫
        assert_eq!(t.autosave(&dir).unwrap(), None);
        let (file, back) = tapper().read_autosave(&dir).unwrap();
        assert_eq!(file, "t.lrc");
        assert!(String::from_utf8_lossy(&back).contains("01.23"));
        // 接著自動存的內容開：時間還在
        let again = Tapper::open(back, "lrc", "t.lrc").unwrap();
        assert!(again.hint().contains("00:01.23"), "{}", again.hint());
        tapper().drop_autosave(&dir).unwrap();
        assert!(tapper().read_autosave(&dir).is_none());
        tapper().drop_autosave(&dir).unwrap();
    }

    /// 不同專輯都有「01.lrc」：各存各的，不接著別首的進度、不蓋掉別首的。
    #[test]
    fn songs_with_the_same_file_name_keep_their_own_progress() {
        let dir = fresh("same-name");
        let open = |s: &str| Tapper::open(s.into(), "lrc", "01.lrc").unwrap();
        let (a, b) = (
            "[00:01.00]あおい空\n[00:05.00]しろい雲\n",
            "[00:02.00]夜の駅で\n[00:06.00]ひとり待つ\n",
        );
        let mut one = open(a);
        one.stamp(1_230, true);
        let p1 = one.autosave(&dir).unwrap().unwrap();
        assert!(open(b).read_autosave(&dir).is_none(), "別首的進度");
        let mut two = open(b);
        two.stamp(2_340, true);
        let p2 = two.autosave(&dir).unwrap().unwrap();
        assert_ne!(p1, p2);
        assert_eq!(p2.file_name().unwrap().to_string_lossy(), "01 (2).lrc");
        let text =
            |t: &Tapper| String::from_utf8(t.read_autosave(&dir).expect("有進度").1).unwrap();
        assert!(text(&open(a)).contains("01.23") && text(&open(b)).contains("02.34"));
        // 存檔也一樣；同一首再存一次是同一個檔
        let (s1, s2) = (one.save(&dir).unwrap(), two.save(&dir).unwrap());
        assert_ne!(s1, s2);
        one.stamp(1_500, true);
        assert_eq!(one.save(&dir).unwrap(), s1);
        // 記住的那個檔被拿掉了：重新找，照樣存得回去
        std::fs::remove_file(&s1).unwrap();
        one.stamp(1_700, true);
        assert_eq!(one.save(&dir).unwrap(), s1);
        // 前一首刪掉之後，後一首的還找得到；再存前一首時用空出來的那個位置
        open(a).drop_autosave(&dir).unwrap();
        assert!(open(a).read_autosave(&dir).is_none() && text(&open(b)).contains("02.34"));
        let mut again = open(a);
        again.stamp(1_230, true);
        assert_eq!(again.autosave(&dir).unwrap().unwrap(), p1);
        // 只刪自己的
        open(b).drop_autosave(&dir).unwrap();
        assert!(open(a).read_autosave(&dir).is_some() && open(b).read_autosave(&dir).is_none());
    }

    /// 存檔時「01.lrc」是別首歌的，存成「01 (2).lrc」：下次開的是那一份，存檔之後又打的進度要接得到；從原檔開也一樣。
    #[test]
    fn progress_after_saving_under_another_name_is_found_again() {
        let dir = fresh("saved-name");
        let song = "[00:01.00]あおい空\n[00:05.00]しろい雲\n";
        std::fs::create_dir_all(dir.join("saved")).unwrap();
        let other = "[00:02.00]夜の駅で\n[00:06.00]ひとり待つ\n";
        std::fs::write(dir.join("saved").join("01.lrc"), other).unwrap();
        let open = |b: Vec<u8>, name: &str| Tapper::open(b, "lrc", name).unwrap();
        let mut t = open(song.into(), "01.lrc");
        t.stamp(1_230, true);
        let first = t.autosave(&dir).unwrap().unwrap();
        assert!(first.ends_with("01.lrc"), "{first:?}");
        let saved = t.save(&dir).unwrap();
        assert!(saved.ends_with("01 (2).lrc"), "{saved:?}");
        assert!(!first.exists(), "舊名稱的那一份都在存好的檔裡了");
        t.click(1, 0);
        t.stamp(5_340, true);
        t.autosave(&dir).unwrap().unwrap();
        for (bytes, name) in [
            (std::fs::read(&saved).unwrap(), "01 (2).lrc"),
            (song.into(), "01.lrc"),
        ] {
            let (_, b) = open(bytes, name).read_autosave(&dir).expect(name);
            assert!(String::from_utf8(b).unwrap().contains("05.34"), "{name}");
        }
        assert_eq!(
            std::fs::read(dir.join("saved").join("01.lrc")).unwrap(),
            other.as_bytes(),
            "別首歌的不動"
        );
    }

    /// 只有數字、符號的歌詞照那些字元比：不會把每一首都當成同一首，也找得回自己的進度。
    #[test]
    fn songs_without_letters_are_told_apart_by_their_symbols() {
        let words = |s: &str| Tapper::open(s.into(), "lrc", "01.lrc").unwrap().words;
        let (a, b) = (words("[00:01.00]1 2 3\n"), words("[00:01.00]★☆★\n"));
        assert!(same_song(&a, &a) && !same_song(&a, &b));
        let none = words("[00:01.00]\n");
        assert!(!same_song(&none, &none), "什麼都沒有：分不出來");
    }

    /// 沒有讀音行的歌：換打點對象跳過「讀音」，繞一圈回到原來的。
    #[test]
    fn cycling_the_target_skips_what_the_song_does_not_have() {
        let mut t = tapper();
        let mut seen = vec![t.target()];
        for _ in 0..3 {
            t.cycle_target();
            seen.push(t.target());
        }
        assert_eq!(seen, [1, 3, 0, 1]);
    }

    #[test]
    fn line_target_puts_the_cursor_on_the_head() {
        let mut t = tapper();
        t.set_target(0);
        assert_eq!(t.target(), 0);
        let (lines, _) = t.view();
        assert!(lines[0].head_cursor);
    }

    #[test]
    fn export_text_is_utf8_with_the_stamped_time() {
        let mut t = tapper();
        t.stamp(1_230, true);
        let (name, text) = t.export_text().unwrap();
        assert_eq!(name, "t.lrc");
        assert!(text.contains("01.23"), "{text}");
        assert!(!text.starts_with('\u{feff}'));
    }

    /// 打好的時間寫不進原本的格式時，存檔的提示要說；都寫得進去時不說。
    #[test]
    fn saving_says_which_stamped_times_the_format_cannot_hold() {
        let dir = fresh("save-lost");
        // 每行只有行頭時間：打到行尾之後，行尾寫不進去
        let mut t = Tapper::open(b"[00:01.00]ab\n[00:05.00]cd\n".to_vec(), "lrc", "s.lrc").unwrap();
        let _ = t.save(&dir).unwrap();
        let before = t.lost();
        for ms in [1_000, 1_500, 2_000, 2_500, 3_000, 3_500] {
            t.stamp(ms, true);
        }
        let path = t.save(&dir).unwrap();
        let text = std::fs::read_to_string(path).unwrap();
        println!("{before:?} → {:?}\n{text}", t.lost());
        assert!(
            t.lost()
                .contains(&crate::codes::code_label("loss.line_end")),
            "{}",
            t.lost()
        );
        // A2：全部寫得進去
        let mut t = tapper();
        for ms in [1_230, 1_500, 2_000, 2_500, 3_000] {
            t.stamp(ms, true);
        }
        let _ = t.save(&dir).unwrap();
        assert_eq!(t.lost(), "");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn saving_writes_the_stamped_time_next_to_the_original_format() {
        let dir = fresh("save");
        let mut t = tapper();
        t.stamp(1_230, true);
        let path = t.save(&dir).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.contains("<00:01.23>") || text.contains("[00:01.23]"),
            "{text}"
        );
        assert!(path.ends_with("saved/t.lrc") || path.ends_with("saved\\t.lrc"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
