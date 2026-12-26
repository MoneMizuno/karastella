//! 讀音自動推測（design/auto-reading §2.1～§2.4）：提示列的行數、預覽、套用（一個復原步驟 `auto_reading`）。
//!
//! 斷詞引擎、我的讀音表、逐字讀音資料由呼叫端交進來（核心不自己開辭典檔；§2.6 的核對雜湊在載入那一層）。
//! 預覽記下文件的版本，套用時版本變了就擋（`Stale`）——預覽開著時又改了歌詞，項目的位置可能已經不對。
//! 學進我的讀音表由畫面端做（它知道哪幾列是你改的、挑的；§2.5），核心只給套用結果。

use crate::autoread::furigana::Furigana;
use crate::autoread::guess::{self, Analyzer, Item, Pick, Refused};
use crate::autoread::scan::{self, At, Cjk};
use crate::autoread::table::Table;
use crate::edit::history::{Step, StepLabel};
use crate::ir::Id;

use super::{ChangeSet, Session};

/// 預覽的內容。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AutoReadingPreview {
    /// 預覽時的文件版本（套用時交回）。
    pub revision: u64,
    /// 要推的項目（照行、再照位置排）。
    pub items: Vec<Item>,
    /// 已經有讀音、整行跳過的行（行的識別碼）。
    pub skipped: Vec<Id>,
    /// 引擎出錯的行數（辭典壞了等；預覽上方說明）。
    pub failed: usize,
}

/// 擋下的原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutoReadingRefusal {
    /// 預覽之後文件改過了。
    Stale,
    /// 打點中（§2.1：打點模式中停用）。
    Tapping,
}

impl Session {
    fn at_of(&self, line: Id) -> Option<At> {
        self.doc
            .tracks
            .iter()
            .enumerate()
            .find_map(|(ti, t)| t.lines.iter().position(|l| l.id == line).map(|li| (ti, li)))
    }

    /// 提示列的 N（§2.4）：是日文時要推的行數，不是日文＝0。
    #[must_use]
    pub fn auto_reading_count(&self, cjk: Cjk) -> usize {
        scan::prompt_count(&self.doc, cjk)
    }

    /// 是不是日文（從選單硬跑時，不是日文先問；§2.1）。
    #[must_use]
    pub fn auto_reading_is_japanese(&self, cjk: Cjk) -> bool {
        scan::is_japanese(&self.doc, cjk)
    }

    /// 預覽：`only` 是選取的行（None＝整首）；`add` 是使用者從「跳過」區逐行加進來的行（只補沒被蓋到的漢字）。
    #[must_use]
    pub fn auto_reading_preview(
        &self,
        only: Option<&[Id]>,
        add: &[Id],
        analyzer: &dyn Analyzer,
        table: &Table,
        song: Option<&str>,
        furigana: Option<&Furigana>,
    ) -> AutoReadingPreview {
        let only_at: Option<Vec<At>> =
            only.map(|v| v.iter().filter_map(|id| self.at_of(*id)).collect());
        let s = scan::scan(&self.doc, only_at.as_deref());
        let added: Vec<At> = add
            .iter()
            .filter_map(|id| self.at_of(*id))
            .filter(|at| s.skipped.contains(at))
            .collect();
        let mut out = AutoReadingPreview {
            revision: self.revision,
            ..AutoReadingPreview::default()
        };
        for at in s.todo.iter().chain(added.iter()) {
            let line = &self.doc.tracks[at.0].lines[at.1];
            match guess::guess_line(*at, line, analyzer, table, song, furigana) {
                Some(items) => out.items.extend(
                    items
                        .into_iter()
                        // 手動加進來的行：被讀音蓋住的字不補（既有時間不自動更改）
                        .filter(|it| !guess::is_covered(line, it.from, it.to)),
                ),
                None => out.failed += 1,
            }
        }
        out.items.sort_by_key(|i| (i.at, i.from));
        out.skipped = s
            .skipped
            .iter()
            .filter(|at| !added.contains(at))
            .map(|at| self.doc.tracks[at.0].lines[at.1].id)
            .collect();
        out
    }

    /// 套用勾了的列；一個復原步驟（`auto_reading`）。回傳每一列的結果（同 `picks` 的順序）。
    /// 一列都沒套上時不建復原步驟。
    pub fn auto_reading_commit(
        &mut self,
        revision: u64,
        picks: &[Pick],
    ) -> Result<(ChangeSet, Vec<Result<(), Refused>>), AutoReadingRefusal> {
        if self.tap.is_some() {
            return Err(AutoReadingRefusal::Tapping);
        }
        if revision != self.revision {
            return Err(AutoReadingRefusal::Stale);
        }
        let before = self.doc.tracks.clone();
        let results = guess::apply(&mut self.doc, picks);
        let count = results.iter().filter(|r| r.is_ok()).count();
        if count == 0 {
            return Ok((self.change_set(Vec::new(), false), results));
        }
        let mut lines: Vec<Id> = picks
            .iter()
            .zip(&results)
            .filter(|(_, r)| r.is_ok())
            .map(|(p, _)| self.doc.tracks[p.at.0].lines[p.at.1].id)
            .collect();
        lines.dedup();
        self.history.push(Step {
            label: StepLabel {
                kind: "auto_reading",
                at: None,
                value: None,
                count,
            },
            patches: Vec::new(),
            meta: None,
            singers: None,
            tracks: Some(Box::new((before, self.doc.tracks.clone()))),
            settings: None,
            stakes: None,
            source: None,
            before: self.selection,
            after: self.selection,
        });
        self.revision += 1;
        self.rebuild_rows();
        Ok((self.change_set(lines, false), results))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::autoread::guess::Token;
    use crate::edit::open::{OpenRequest, open_lyrics};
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
        .unwrap_or_else(|_| unreachable!());
        Session::from_opened(opened, text.as_bytes().to_vec())
    }

    /// 假的斷詞：「星」「空」「海」各一個詞。
    struct Fake;

    impl Analyzer for Fake {
        fn analyze(&self, text: &str) -> Option<Vec<Token>> {
            let mut out = Vec::new();
            for (i, c) in text.chars().enumerate() {
                let r = match c {
                    '星' => "ホシ",
                    '空' => "ソラ",
                    '海' => "ウミ",
                    _ => continue,
                };
                out.push(Token {
                    from: i,
                    to: i + 1,
                    reading: Some(r.into()),
                    alternatives: Vec::new(),
                });
            }
            Some(out)
        }
    }

    fn picks(p: &AutoReadingPreview) -> Vec<Pick> {
        p.items
            .iter()
            .map(|i| Pick {
                at: i.at,
                from: i.from,
                to: i.to,
                reading: i.candidates[0].clone(),
                parts: i.parts.clone(),
            })
            .collect()
    }

    #[test]
    fn preview_commit_undo() {
        let mut s = session("[00:01.00]星が光る\n[00:03.00]空と海\n");
        assert_eq!(s.auto_reading_count(Cjk::Auto), 2);
        let p = s.auto_reading_preview(None, &[], &Fake, &Table::default(), None, None);
        assert_eq!(p.items.len(), 3);
        assert!(p.skipped.is_empty());
        let (cs, res) = s
            .auto_reading_commit(p.revision, &picks(&p))
            .unwrap_or_else(|_| unreachable!());
        assert!(res.iter().all(Result::is_ok));
        assert_eq!(cs.lines.len(), 2);
        assert_eq!(s.auto_reading_count(Cjk::Auto), 0, "都有讀音了");
        // 再預覽：兩行都在跳過區
        let p2 = s.auto_reading_preview(None, &[], &Fake, &Table::default(), None, None);
        assert!(p2.items.is_empty());
        assert_eq!(p2.skipped.len(), 2);
        // 舊的預覽不能再套
        assert_eq!(
            s.auto_reading_commit(p.revision, &picks(&p)).err(),
            Some(AutoReadingRefusal::Stale)
        );
        // 一個復原步驟
        assert!(s.undo().is_some());
        assert_eq!(s.auto_reading_count(Cjk::Auto), 2);
    }

    /// 雙行顯示時，讀音的增減會多（少）一列：變更集要說列變了，畫面才會整份重畫（不然最後幾列看不到）。
    #[test]
    fn reading_rows_are_told_when_they_come_and_go() {
        use crate::edit::session::{Selection, Station};
        use crate::project::ReadingDisplay;
        let mut s = session("[00:01.00]星が光る\n[00:03.00]空と海\n[00:05.00]あい\n");
        assert!(s.set_reading_display(ReadingDisplay::DualLine).reordered);
        assert_eq!(s.row_count(), 3);
        let p = s.auto_reading_preview(None, &[], &Fake, &Table::default(), None, None);
        let (cs, _) = s
            .auto_reading_commit(p.revision, &picks(&p))
            .unwrap_or_else(|_| unreachable!());
        assert!(cs.reordered, "多了兩列讀音");
        assert_eq!(s.row_count(), 5);
        // 只移動選取：列沒有變，不可以整份重畫
        let (t, l) = (
            s.document().tracks[0].id,
            s.document().tracks[0].lines[2].id,
        );
        s.select(Selection::at(t, l, Station::Unit(0)));
        assert!(!s.move_selection_noop().reordered);
        // 手動加讀音：第一次多一列，改字不會再多
        let plan = s
            .ruby_plan(0, 1, "か", &[])
            .unwrap_or_else(|_| unreachable!());
        let cs = s
            .reading_commit(plan.revision)
            .unwrap_or_else(|_| unreachable!());
        assert!(cs.reordered);
        assert_eq!(s.row_count(), 6);
        let plan = s
            .ruby_plan(0, 1, "き", &[])
            .unwrap_or_else(|_| unreachable!());
        let cs = s
            .reading_commit(plan.revision)
            .unwrap_or_else(|_| unreachable!());
        assert!(!cs.reordered, "列沒有變");
        // 復原、重做：同樣要說
        assert!(!s.undo().unwrap_or_else(|| unreachable!()).reordered);
        assert!(s.undo().unwrap_or_else(|| unreachable!()).reordered);
        assert_eq!(s.row_count(), 5);
        assert!(s.redo().unwrap_or_else(|| unreachable!()).reordered);
        assert_eq!(s.row_count(), 6);
        // 不是雙行：讀音沒有自己的一列
        s.set_reading_display(ReadingDisplay::Ruby);
        assert!(!s.undo().unwrap_or_else(|| unreachable!()).reordered);
        assert_eq!(s.row_count(), 3);
    }

    #[test]
    fn added_line_only_fills_uncovered_kanji() {
        // 第二行已經有「空」的讀音（@Ruby）：整行跳過；加進來時只補「海」
        let mut s = session(
            "[00:01.00]星が光る\n[00:03.00]<00:03.00>空<00:03.50>と<00:04.00>海<00:04.50>\n@Ruby1=空,そら\n",
        );
        let p = s.auto_reading_preview(None, &[], &Fake, &Table::default(), None, None);
        assert_eq!(p.items.len(), 1);
        assert_eq!(p.skipped.len(), 1);
        let line2 = p.skipped[0];
        let p = s.auto_reading_preview(None, &[line2], &Fake, &Table::default(), None, None);
        let surfaces: Vec<&str> = p.items.iter().map(|i| i.surface.as_str()).collect();
        assert_eq!(surfaces, vec!["星", "海"]);
        assert!(p.skipped.is_empty());
        let (_, res) = s
            .auto_reading_commit(p.revision, &picks(&p))
            .unwrap_or_else(|_| unreachable!());
        assert!(res.iter().all(Result::is_ok));
    }
}
