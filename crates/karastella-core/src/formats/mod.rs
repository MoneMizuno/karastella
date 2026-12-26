//! 格式：FormatId、詞法、偵測（`docs/spec/formats/`）。

pub mod ass_read;
pub mod ass_text;
pub mod ass_write;
pub mod lrc_lex;
pub mod lrc_read;
pub mod lrc_write;
mod meta_fill;
pub mod read;
pub(crate) mod readback;
pub(crate) mod reopen;
pub(crate) mod separate;
pub mod sniff;
pub mod srt_read;
pub mod srt_write;
pub(crate) mod sublayout;
pub mod subtitle_time;
pub mod vtt_read;
pub mod vtt_retime;
pub mod vtt_text;
pub mod vtt_write;
pub mod write;

use std::fmt;

/// 資源上限的預設值（formats/README §5.3）。
pub mod limits {
    /// 檔案大小（原檔位元組）。
    pub const FILE_BYTES: u64 = 32 * 1024 * 1024;
}

/// 內建格式（ir-reference §4.9 的 FormatId；外掛是 `ext:<id>`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FormatId {
    /// 同分時的順序就是宣告的順序（README §7.3）：特徵越專屬的越前面。
    Vtt,
    Ass,
    Srt,
    A2,
    Dot,
    Spec,
    Simple,
}

impl FormatId {
    /// 同分時的優先順序（README §7.3）。
    pub const ORDER: [FormatId; 7] = [
        FormatId::Vtt,
        FormatId::Ass,
        FormatId::Srt,
        FormatId::A2,
        FormatId::Dot,
        FormatId::Spec,
        FormatId::Simple,
    ];

    /// SourceInfo.format 的字串。
    pub fn as_str(self) -> &'static str {
        match self {
            FormatId::Vtt => "vtt",
            FormatId::Ass => "ass",
            FormatId::Srt => "srt",
            FormatId::A2 => "a2",
            FormatId::Dot => "dot",
            FormatId::Spec => "spec",
            FormatId::Simple => "simple",
        }
    }

    /// LRC 系列四種寫法之一。
    pub fn is_lrc(self) -> bool {
        matches!(
            self,
            FormatId::A2 | FormatId::Dot | FormatId::Spec | FormatId::Simple
        )
    }

    /// 這個格式規定的編碼是 UTF-8（encoding-detection §3.5；目前只有 WebVTT）。
    pub fn requires_utf8(self) -> bool {
        self == FormatId::Vtt
    }

    /// 副檔名加分（百分點；README §7.2 與各分冊）。副檔名已轉小寫、不含點。
    pub fn ext_bonus(self, ext: &str) -> u32 {
        match (self, ext) {
            (FormatId::A2 | FormatId::Dot | FormatId::Spec | FormatId::Simple, "lrc") => 5,
            (FormatId::Spec, "kra") => 10,
            (FormatId::A2 | FormatId::Dot, "kra") => 5,
            (FormatId::Srt, "srt") | (FormatId::Vtt, "vtt") | (FormatId::Ass, "ass" | "ssa") => 10,
            _ => 0,
        }
    }
}

impl fmt::Display for FormatId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// 這個格式有內建的 reader 與 writer 嗎（七種都有；外掛格式另外問外掛）。
pub fn implemented(_f: FormatId) -> bool {
    true
}

/// 照格式讀（指定格式時不跑 sniffer）。還沒有 reader 的格式回傳 None。
pub fn read_as(
    format: FormatId,
    bytes: &[u8],
    opts: &read::ReadOptions,
) -> Option<Result<read::ReadOutput, read::ReadError>> {
    match format {
        FormatId::A2 | FormatId::Simple | FormatId::Spec | FormatId::Dot => {
            Some(lrc_read::read(bytes, format, opts))
        }
        FormatId::Srt => Some(srt_read::read(bytes, opts)),
        FormatId::Vtt => Some(vtt_read::read(bytes, opts)),
        FormatId::Ass => Some(ass_read::read(bytes, opts)),
    }
}

/// 照寫檔選項的格式寫。還沒有 writer 的格式回傳 None。
pub fn write_as(
    doc: &crate::ir::Document,
    opts: &write::WriteOptions,
    original: Option<&[u8]>,
) -> Option<Result<write::WriteOutput, write::WriteError>> {
    // 只有結構化欄位、沒有標籤的曲目資訊：補上目標格式的標籤，寫不出的列入 loss.meta
    let (filled, meta_lost) = meta_fill::fill(doc, opts.format, opts.artist_join.as_str());
    let (doc, original) = match &filled {
        Some(d) => (d, None),
        None => (doc, original),
    };
    // 整份都沒有讀音：雙行的讀音行只會把每一句再寫一次（ASS 的預設就是雙行，選擇也會從別種格式帶過來），一律摺疊
    let folded = write::WriteOptions {
        dual_fold: true,
        ..*opts
    };
    let opts = if opts.reading.dual() && sublayout::no_readings(doc) {
        &folded
    } else {
        opts
    };
    let written = match opts.format {
        FormatId::A2 | FormatId::Simple | FormatId::Spec | FormatId::Dot => {
            lrc_write::write(doc, opts, original)
        }
        // 字幕格式的另存翻譯檔（README §8.2）
        FormatId::Srt if opts.translation == write::TranslationOutput::Separate => {
            separate::write(doc, opts, srt_write::write)
        }
        FormatId::Vtt if opts.translation == write::TranslationOutput::Separate => {
            separate::write(doc, opts, vtt_write::write)
        }
        FormatId::Ass if opts.translation == write::TranslationOutput::Separate => {
            separate::write(doc, opts, ass_write::write)
        }
        FormatId::Srt => srt_write::write(doc, opts, original),
        FormatId::Vtt => vtt_write::write(doc, opts, original),
        FormatId::Ass => ass_write::write(doc, opts, original),
    };
    Some(written.map(|mut out| {
        if meta_lost > 0 {
            write::add_count(&mut out.losses, "loss.meta", meta_lost);
        }
        // 寫出後的偵測（README §8.5）；走原檔位元組捷徑（輸出就是原檔）時不做
        let shortcut = original.is_some_and(|b| out.files.len() == 1 && out.files[0].bytes == b);
        if !shortcut {
            reopen::check(&mut out, opts.format, opts.encoding);
        }
        out
    }))
}
