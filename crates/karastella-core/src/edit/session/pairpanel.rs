//! 「翻譯」面板（studio-ui §1.9；翻譯、羅馬字、同時歌詞軌共用）。
//!
//! - 選一條非主軌，逐行列出每一行主歌詞與這條軌上配對到它的行；沒有配對的行接在它所屬那一組的後面（屬於「第一行之前」的
//!   排在最上面），標「未配對」。主軌的原樣行不列。
//! - 在某一行主歌詞旁輸入，就是新增配對到那一行的行（這裡）；改已有的行走原地改字（tap-flow §6.1），清空走刪除行——
//!   兩者都是既有的指令，Studio 照它們的規則先問。
//! - 新的文字：同時歌詞軌照切分規則切成單位；翻譯、羅馬字軌整行存成一個單位（ir-reference §5.3）。新行在軌裡的位置照
//!   「軌裡的順序」（照組排好）。一個復原步驟。

use super::Session;
use super::textpanel::fresh_line;
use super::tracks::TrackRefusal;
use crate::edit::groups::{self, Owner};
use crate::edit::history::{self, Step, StepLabel};
use crate::ir::{Id, Line, LineKind, TrackRole, Word};
use crate::segment::Rules;

/// 面板的一列。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairRow {
    /// 主歌詞行（未配對的列是 None）
    pub main: Option<Id>,
    /// 主歌詞是第幾行（從 1 起；未配對的列是 None）
    pub number: Option<usize>,
    pub main_text: String,
    /// 這條軌上的行（還沒有時 None）
    pub line: Option<Id>,
    pub text: String,
}

fn text_of(l: &Line) -> String {
    l.words.iter().map(|w| w.text.as_str()).collect()
}

impl Session {
    /// 「翻譯」面板的列（照歌詞表的順序）。主軌與找不到的軌不列。
    pub fn pair_rows(&self, track: Id) -> Result<Vec<PairRow>, TrackRefusal> {
        let t = self
            .doc
            .tracks
            .iter()
            .find(|t| t.id == track)
            .ok_or(TrackRefusal::BadTarget)?;
        if t.role == TrackRole::Main {
            return Err(TrackRefusal::MainTrack);
        }
        let main = self.doc.main_track();
        let own = groups::owners(main, t);
        let row_of = |l: &Line| PairRow {
            main: None,
            number: None,
            main_text: String::new(),
            line: Some(l.id),
            text: text_of(l),
        };
        let mut out = Vec::new();
        // 第一行之前的未配對行
        for (k, l) in t.lines.iter().enumerate() {
            if l.kind == LineKind::Lyric && l.pair.is_none() && own[k] == Owner::BeforeFirst {
                out.push(row_of(l));
            }
        }
        let Some(main) = main else {
            return Ok(out);
        };
        for (mi, ml) in main.lines.iter().enumerate() {
            if ml.kind != LineKind::Lyric {
                continue;
            }
            let paired = t
                .lines
                .iter()
                .find(|l| l.kind == LineKind::Lyric && l.pair == Some(ml.id));
            out.push(PairRow {
                main: Some(ml.id),
                number: Some(mi + 1),
                main_text: text_of(ml),
                line: paired.map(|l| l.id),
                text: paired.map(text_of).unwrap_or_default(),
            });
            for (k, l) in t.lines.iter().enumerate() {
                if l.kind == LineKind::Lyric && l.pair.is_none() && own[k] == Owner::Main(mi) {
                    out.push(row_of(l));
                }
            }
        }
        Ok(out)
    }

    /// 在主歌詞行 `main` 旁新增配對到它的行（這條軌上還沒有配到它的行時）；回傳新行的 id。一個復原步驟。
    pub fn add_pair_line(
        &mut self,
        track: Id,
        main: Id,
        text: &str,
        rules: &Rules,
    ) -> Result<(Id, super::ChangeSet), TrackRefusal> {
        if self.read_only().is_some() {
            return Err(TrackRefusal::ReadOnly);
        }
        let text = text.trim_end_matches(['\r', '\n']);
        if text.is_empty() {
            return Err(TrackRefusal::Unchanged);
        }
        let ti = self
            .doc
            .tracks
            .iter()
            .position(|t| t.id == track)
            .ok_or(TrackRefusal::BadTarget)?;
        let role = self.doc.tracks[ti].role;
        if role == TrackRole::Main {
            return Err(TrackRefusal::MainTrack);
        }
        self.main_target(main)?;
        if self.doc.tracks[ti]
            .lines
            .iter()
            .any(|l| l.pair == Some(main))
        {
            return Err(TrackRefusal::AlreadyPaired);
        }
        let mut doc = self.doc.clone();
        let mut next = doc.next_id;
        let mut alloc = || {
            let id = next;
            next = Id::new(id.get().saturating_add(1)).unwrap_or(id);
            id
        };
        let mut line = if role == TrackRole::Simultaneous {
            fresh_line(text, rules, &mut alloc)
        } else {
            // 翻譯、羅馬字：整行一個單位
            let mut l = Line::new(alloc());
            l.words = vec![Word::new(alloc(), text)];
            l
        };
        doc.next_id = next;
        line.pair = Some(main);
        let id = line.id;
        doc.tracks[ti].lines.push(line);
        groups::sort_by_groups(&mut doc);
        let patches = history::diff(&self.doc, &doc);
        let lines: Vec<Id> = patches
            .iter()
            .flat_map(|p| p.lines.iter().map(|x| x.0))
            .collect();
        self.doc = doc;
        let sel = self.selection;
        self.history.push(Step {
            label: StepLabel {
                kind: "pair_line_add",
                at: Some((track, id, None)),
                value: None,
                count: 1,
            },
            patches,
            meta: None,
            singers: None,
            tracks: None,
            settings: None,
            stakes: None,
            source: None,
            before: sel,
            after: sel,
        });
        self.revision += 1;
        self.rebuild_rows();
        Ok((id, self.change_set(lines, true)))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::edit::open::{OpenRequest, open_lyrics};
    use crate::edit::session::TrackSpec;
    use crate::plugins::host::{Host, NoCalls};
    use crate::settings::Settings;

    fn session(text: &str) -> Session {
        let calls = NoCalls;
        let host = Host::new(std::iter::empty(), &calls);
        let opened = open_lyrics(
            &host,
            &Settings::default(),
            &OpenRequest {
                bytes: text.as_bytes().to_vec(),
                ext: "lrc".into(),
                ..OpenRequest::default()
            },
        )
        .unwrap();
        Session::from_opened(opened, text.as_bytes().to_vec())
    }

    fn add_track(s: &mut Session, role: TrackRole) -> Id {
        s.add_track(&TrackSpec {
            role,
            name: None,
            lang: None,
            scheme: None,
            default_part: None,
            order: None,
        })
        .unwrap()
        .0
    }

    const TEXT: &str = "[00:01.00]あいう\n[00:03.00]かきく\n[xx]\n[00:05.00]さしす\n";

    #[test]
    fn rows_list_main_lines_and_new_lines_are_paired() {
        let mut s = session(TEXT);
        let m: Vec<Id> = s.document().tracks[0].lines.iter().map(|l| l.id).collect();
        let tr = add_track(&mut s, TrackRole::Translation);
        let rows = s.pair_rows(tr).unwrap();
        // 原樣行不列；主歌詞是第幾行照主軌
        let mains: Vec<(Option<Id>, Option<usize>)> =
            rows.iter().map(|r| (r.main, r.number)).collect();
        let lyric: Vec<usize> = s.document().tracks[0]
            .lines
            .iter()
            .enumerate()
            .filter(|(_, l)| l.kind == LineKind::Lyric)
            .map(|(i, _)| i + 1)
            .collect();
        assert_eq!(mains.len(), lyric.len());
        assert!(rows.iter().all(|r| r.line.is_none()));
        // 翻譯：整行一個單位、配到那一行
        let (id, _) = s
            .add_pair_line(tr, m[1], "two words", &Rules::default())
            .unwrap();
        let line = s.document().tracks[1]
            .lines
            .iter()
            .find(|l| l.id == id)
            .unwrap();
        assert_eq!(line.words.len(), 1);
        assert_eq!(line.pair, Some(m[1]));
        let row = s
            .pair_rows(tr)
            .unwrap()
            .into_iter()
            .find(|r| r.main == Some(m[1]))
            .unwrap();
        assert_eq!((row.line, row.text.as_str()), (Some(id), "two words"));
        // 已經有配到那一行的：拒絕（改字走原地改字）
        assert_eq!(
            s.add_pair_line(tr, m[1], "again", &Rules::default())
                .unwrap_err(),
            TrackRefusal::AlreadyPaired
        );
        assert_eq!(
            s.add_pair_line(tr, m[0], "", &Rules::default())
                .unwrap_err(),
            TrackRefusal::Unchanged
        );
        // 一步復原
        s.undo().unwrap();
        assert!(s.document().tracks[1].lines.is_empty());
    }

    #[test]
    fn simultaneous_lines_are_segmented_and_unpaired_rows_follow_their_group() {
        let mut s = session(TEXT);
        let m: Vec<Id> = s.document().tracks[0].lines.iter().map(|l| l.id).collect();
        let sim = add_track(&mut s, TrackRole::Simultaneous);
        let (id, _) = s
            .add_pair_line(sim, m[0], "たちつ", &Rules::default())
            .unwrap();
        let line = s.document().tracks[1]
            .lines
            .iter()
            .find(|l| l.id == id)
            .unwrap();
        assert!(line.words.len() > 1, "同時歌詞照切分規則切");
        // 第二行也配一行，然後把它改成未配對：沒有時間、跟著軌裡的前一行 → 列在第一行那一組的後面、標未配對
        let (b, _) = s
            .add_pair_line(sim, m[1], "なに", &Rules::default())
            .unwrap();
        s.doc.tracks[1]
            .lines
            .iter_mut()
            .find(|l| l.id == b)
            .unwrap()
            .pair = None;
        s.rebuild_rows();
        let rows = s.pair_rows(sim).unwrap();
        let got: Vec<(Option<Id>, Option<Id>)> =
            rows.iter().take(3).map(|r| (r.main, r.line)).collect();
        assert_eq!(
            got,
            [(Some(m[0]), Some(id)), (None, Some(b)), (Some(m[1]), None)]
        );
        // 第一行也取消配對：它沒有前一行 → 屬於「第一行之前」，排在最上面
        s.doc.tracks[1]
            .lines
            .iter_mut()
            .find(|l| l.id == id)
            .unwrap()
            .pair = None;
        s.rebuild_rows();
        let rows = s.pair_rows(sim).unwrap();
        assert_eq!((rows[0].main, rows[0].line), (None, Some(id)));
        let main = s.document().tracks[0].id;
        assert_eq!(s.pair_rows(main).unwrap_err(), TrackRefusal::MainTrack);
    }
}
