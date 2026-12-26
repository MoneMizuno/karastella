//! 只有結構化欄位、沒有標籤的曲目資訊（例：外掛讀進來的）換格式寫出時，補上目標格式的標籤
//! （ir-reference §4.2「檔頭怎麼寫出」）。
//!
//! 某一項在 tags 裡完全沒有標籤（兩族都沒有）時，照目標格式的對應鍵新增一個標籤（沒有 raw、放在檔頭、
//! 接在原有的標籤後面，原有標籤的索引不變）；目標格式沒有對應鍵的列入 `loss.meta`（沒有 IR 位置，只算數）。
//! 辨識會填的 credits、title_display 不在這裡：辨識得來的值不寫出（§4.2「標籤值優先」）。

use crate::formats::FormatId;
use crate::ir::{Document, MetaTag, TagOrigin};

/// 這裡處理的欄位，和它在兩族的鍵（小寫；ASS 的 `Title:` 由 ASS writer 照 title 寫，不必補）。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Title,
    Artists,
    Album,
    By,
    EditedBy,
    Length,
}

impl Field {
    const ALL: [Field; 6] = [
        Field::Title,
        Field::Artists,
        Field::Album,
        Field::By,
        Field::EditedBy,
        Field::Length,
    ];

    /// （LRC 的鍵, 仕様書的鍵）
    fn keys(self) -> (Option<&'static str>, Option<&'static str>) {
        match self {
            Field::Title => (Some("ti"), Some("Title")),
            Field::Artists => (Some("ar"), Some("Artist")),
            Field::Album => (Some("al"), Some("Album")),
            Field::By => (Some("by"), Some("TaggingBy")),
            Field::EditedBy => (None, Some("EditedBy")),
            Field::Length => (Some("length"), None),
        }
    }

    fn value(self, doc: &Document, join: &str) -> Option<String> {
        let m = &doc.meta;
        let v = match self {
            Field::Title => m.title.clone(),
            Field::Artists => (!m.artists.is_empty()).then(|| m.artists.join(join)),
            Field::Album => m.album.clone(),
            Field::By => m.by.clone(),
            Field::EditedBy => m.edited_by.clone(),
            Field::Length => m.length_ms.map(|v| v.get().to_string()),
        };
        v.filter(|s| !s.is_empty())
    }

    fn tagged(self, doc: &Document) -> bool {
        let (lrc, spec) = self.keys();
        doc.meta.tags.iter().any(|t| {
            let k = |want: Option<&str>| want.is_some_and(|w| t.key.eq_ignore_ascii_case(w));
            match t.origin {
                TagOrigin::Lrc => k(lrc),
                TagOrigin::Spec => k(spec),
                TagOrigin::Ass => self == Field::Title && t.key.eq_ignore_ascii_case("title"),
                _ => false,
            }
        })
    }
}

/// 補好的文件（沒有要補的時候 None），和寫不出的項數（列入 `loss.meta`）。
pub(crate) fn fill(doc: &Document, format: FormatId, join: &str) -> (Option<Document>, usize) {
    let mut added: Vec<MetaTag> = Vec::new();
    let mut lost = 0usize;
    for f in Field::ALL {
        if f.tagged(doc) {
            continue;
        }
        let Some(value) = f.value(doc, join) else {
            continue;
        };
        let (lrc, spec) = f.keys();
        // 長度只在原本有 `[length:]` 時跟著輸出（§4.2 的表）：沒有標籤時哪一種都不寫
        let tag = match format {
            FormatId::A2 | FormatId::Simple | FormatId::Dot if f != Field::Length => {
                lrc.map(|k| (k, TagOrigin::Lrc))
            }
            FormatId::Spec if f != Field::Length => spec.map(|k| (k, TagOrigin::Spec)),
            // ASS 的新檔照 title 寫 `Title:`（ass §7.1）
            FormatId::Ass if f == Field::Title => continue,
            _ => None,
        };
        match tag {
            Some((key, origin)) => added.push(MetaTag {
                key: key.to_string(),
                value,
                origin,
                raw: None,
                after_line: None,
            }),
            None => lost += 1,
        }
    }
    if added.is_empty() {
        return (None, lost);
    }
    let mut d = doc.clone();
    d.meta.tags.extend(added);
    (Some(d), lost)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use crate::formats::read::ReadOptions;
    use crate::formats::write::{JoinSep, WriteOptions};
    use crate::formats::{FormatId, read_as, write_as};
    use crate::ir::{Document, Ms};

    /// 只有結構化欄位、沒有標籤的文件（外掛讀進來的樣子）。
    fn untagged() -> Document {
        let r = read_as(FormatId::A2, b"[00:01.00]a\n", &ReadOptions::default())
            .unwrap()
            .unwrap();
        let mut d = r.document;
        d.source = None;
        d.meta.title = Some("T".into());
        d.meta.artists = vec!["A".into(), "B".into()];
        d.meta.by = Some("Y".into());
        d.meta.edited_by = Some("E".into());
        d.meta.length_ms = Ms::new(180_000);
        d
    }

    fn write(d: &Document, f: FormatId, join: &str) -> (String, Option<usize>) {
        let mut o = WriteOptions::new(f);
        o.artist_join = JoinSep::new(join).unwrap();
        let out = write_as(d, &o, None).unwrap().unwrap();
        let meta = out
            .losses
            .iter()
            .find(|l| l.code == "loss.meta")
            .map(|l| l.count);
        (String::from_utf8(out.files[0].bytes.clone()).unwrap(), meta)
    }

    #[test]
    fn untagged_fields_get_the_target_keys() {
        let d = untagged();
        // A2：標題、演唱者、製作者寫成標籤；編輯者與長度沒有對應鍵
        let (t, lost) = write(&d, FormatId::A2, "、");
        assert!(
            t.starts_with("[ti:T]\n[ar:A、B]\n[by:Y]\n[00:01.00]a"),
            "{t}"
        );
        assert_eq!(lost, Some(2));
        // 讀回來的結構化欄位相同（演唱者照讀檔的分隔符拆回來）
        let back = read_as(FormatId::A2, t.as_bytes(), &ReadOptions::default())
            .unwrap()
            .unwrap()
            .document;
        assert_eq!(back.meta.title.as_deref(), Some("T"));
        assert_eq!(back.meta.artists, ["A", "B"]);
        assert_eq!(back.meta.by.as_deref(), Some("Y"));
        // 仕様書：編輯者也有鍵；只少長度
        let (t, lost) = write(&d, FormatId::Spec, " / ");
        for want in ["@Title=T", "@Artist=A / B", "@TaggingBy=Y", "@EditedBy=E"] {
            assert!(t.contains(want), "{want}: {t}");
        }
        assert_eq!(lost, Some(1));
        // ASS 的新檔本來就寫 Title；其他四項沒有鍵
        let (t, lost) = write(&d, FormatId::Ass, "、");
        assert!(t.contains("Title: T"), "{t}");
        assert_eq!(lost, Some(4));
        // SRT 什麼都沒有
        let (t, lost) = write(&d, FormatId::Srt, "、");
        assert!(!t.contains('T'), "{t}");
        assert_eq!(lost, Some(5));
    }

    #[test]
    fn tagged_fields_and_recognized_values_are_left_alone() {
        // 有標籤的照標籤走（任一族都算），不重複補
        let r = read_as(
            FormatId::A2,
            b"[ti:T]\n[00:01.00]a\n",
            &ReadOptions::default(),
        )
        .unwrap()
        .unwrap();
        let mut d = r.document;
        d.source = None;
        let (t, lost) = write(&d, FormatId::A2, "、");
        assert_eq!(t.matches("[ti:").count(), 1, "{t}");
        assert_eq!(lost, None);
        // 辨識得來的值（製作資訊、顯示用標題）不寫出、也不列入
        d.meta.title_display = Some("D".into());
        d.meta.credits.push(crate::ir::Credit {
            role: crate::ir::CreditRole::Lyrics,
            label: None,
            value: "L".into(),
        });
        let (t, lost) = write(&d, FormatId::A2, "、");
        assert!(!t.contains("[lr:") && !t.contains('D'), "{t}");
        assert_eq!(lost, None);
    }
}
