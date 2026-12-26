//! WebVTT 的模板照角色換時間戳（`docs/spec/formats/webvtt.md` §6.4 第 3 點）：
//! 模板裡的時間戳照 §4.1、§4.2 得到角色，換成這次的值、拿掉這次不寫的、插入模板裡沒有的。
//! 時間順序限制（第 4 點）與會失去的資訊由 writer 處理；這裡只管文字。

use crate::formats::srt_read::TimeForm;
use crate::formats::vtt_read::is_player_mismatch;
use crate::formats::vtt_text::{CueText, TextNote, char_ref};
use crate::formats::vtt_write::fmt_time;

/// 時間戳的角色（位置是 cue 的 `<rt>` 外文字的字元位置）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Role {
    /// 從第 p 個字開始的單位的開始。
    Start(usize),
    /// 到第 q 個字結束的單位的明寫結束。
    End(usize),
    /// 親文字範圍（a, b）的讀音裡、從讀音第 k 個字開始的段的開始。
    Seg(usize, usize, usize),
}

/// 寫出的一個時間戳。
#[derive(Clone, Debug)]
pub struct Item {
    pub role: Role,
    pub ms: i64,
    /// 文件順序：（位元組位置、插入的在前、同一處的先後）。
    key: (usize, u8, u8),
    src: Src,
    dropped: bool,
}

#[derive(Clone, Debug)]
enum Src {
    /// 模板裡原本的時間戳（範圍、要寫的文字）。
    Kept(usize, usize, String),
    /// 插入的時間戳。
    Inserted(usize, String),
}

/// 換好的模板。
#[derive(Debug)]
pub struct Edits<'t> {
    template: &'t str,
    items: Vec<Item>,
    /// 拿掉的時間戳（位元組範圍）。
    removed: Vec<(usize, usize)>,
    /// 要寫成 `&lt;` 的 `<`（位元組位置）。
    lt: Vec<usize>,
}

/// 插入的種類：照「結束標籤之後、開始標籤之前」，開始也排在同一處的時間戳之後。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Start,
    End,
}

/// 空隙 [g0, g1) 裡的插入點。
fn insert_point(t: &str, g0: usize, g1: usize, kind: Kind) -> usize {
    let b = t.as_bytes();
    let mut j = g0;
    while j < g1 {
        if b[j] != b'<' {
            break;
        }
        let Some(close) = t[j..g1].find('>') else {
            break;
        };
        let inner = &t[j + 1..j + close];
        let next = j + close + 1;
        if inner.starts_with('/') {
            j = next;
            continue;
        }
        if inner.as_bytes().first().is_some_and(u8::is_ascii_digit) {
            if kind == Kind::Start {
                j = next;
                continue;
            }
            break;
        }
        let name_end = inner
            .find(|c: char| c == '.' || c.is_ascii_whitespace() || c == '\u{000C}')
            .unwrap_or(inner.len());
        if &inner[..name_end] == "rt" {
            // 整個 `<rt>…</rt>`（省略 `</rt>` 時到 `</ruby>` 之前）算前一組的
            let rest = &t[next..g1];
            let end = match (rest.find("</rt>"), rest.find("</ruby>")) {
                (Some(a), Some(r)) if a < r => next + a + "</rt>".len(),
                (Some(a), None) => next + a + "</rt>".len(),
                (_, Some(r)) => next + r,
                (None, None) => g1,
            };
            j = end;
            continue;
        }
        break;
    }
    j
}

/// 讀者照 §4.1 給 `<rt>` 外時間戳的角色：（時間戳的序號、角色）。
fn base_roles(ct: &CueText) -> Vec<(usize, Option<Role>)> {
    let len = ct.base.len();
    let mut out = Vec::new();
    let mut k = 0usize;
    while k < ct.stamps.len() {
        let p = ct.stamps[k].0;
        let from = k;
        while k < ct.stamps.len() && ct.stamps[k].0 == p {
            k += 1;
        }
        let n = k - from;
        let (before, after) = (p > 0 && len > 0, p < len && len > 0);
        for j in 0..n {
            let role = match (before, after) {
                (true, true) if n == 1 => Some(Role::Start(p)),
                (true, true) if j == 0 => Some(Role::End(p)),
                (true, true) if j == n - 1 => Some(Role::Start(p)),
                (false, true) if j == n - 1 => Some(Role::Start(p)),
                (true, false) if j == 0 => Some(Role::End(p)),
                _ => None,
            };
            out.push((from + j, role));
        }
    }
    out
}

/// 原本時間戳的寫法：值沒變的照原文（修正播放器讀不了的寫法時，表一的寫法改成規格寫法）；
/// 變了的用規格寫法，有沒有寫小時照原本（1 小時以上一定寫）。
fn kept_text(t: &str, pos: usize, end: usize, form: &TimeForm, ms: i64, fix: bool) -> String {
    let had_hours = form.hour_digits.is_some();
    if form.ms == ms && !(fix && is_player_mismatch(form)) {
        return t[pos..end].to_string();
    }
    format!("<{}>", fmt_time(ms, !had_hours))
}

impl<'t> Edits<'t> {
    /// `rubies`：這次要寫成 `<ruby>` 的讀音的親文字範圍；`wants`：這次要寫的時間戳。
    pub fn new(
        template: &'t str,
        ct: &CueText,
        rubies: &[(usize, usize)],
        wants: &[(Role, i64)],
        omit_hours: bool,
        fix_player: bool,
    ) -> Edits<'t> {
        let want = |r: Role| wants.iter().find(|w| w.0 == r).map(|w| w.1);
        let mut items: Vec<Item> = Vec::new();
        let mut removed: Vec<(usize, usize)> = Vec::new();
        let mut have: Vec<Role> = Vec::new();
        for (si, role) in base_roles(ct) {
            let st = ct.stamps[si].1;
            match role.and_then(|r| want(r).map(|ms| (r, ms))) {
                Some((r, ms)) if !have.contains(&r) => {
                    have.push(r);
                    let text = kept_text(template, st.pos, st.end, &st.form, ms, fix_player);
                    items.push(Item {
                        role: r,
                        ms,
                        key: (st.pos, 1, 0),
                        src: Src::Kept(st.pos, st.end, text),
                        dropped: false,
                    });
                }
                _ => removed.push((st.pos, st.end)),
            }
        }
        for g in &ct.groups {
            let n = g.reading.chars().count();
            let matched = rubies.contains(&g.base);
            let mut k = 0usize;
            while k < g.stamps.len() {
                let p = g.stamps[k].0;
                let from = k;
                while k < g.stamps.len() && g.stamps[k].0 == p {
                    k += 1;
                }
                for j in from..k {
                    let st = g.stamps[j].1;
                    let role = Role::Seg(g.base.0, g.base.1, p);
                    let ok = matched && j == k - 1 && p < n && !have.contains(&role);
                    match want(role).filter(|_| ok) {
                        Some(ms) => {
                            have.push(role);
                            let text =
                                kept_text(template, st.pos, st.end, &st.form, ms, fix_player);
                            items.push(Item {
                                role,
                                ms,
                                key: (st.pos, 1, 0),
                                src: Src::Kept(st.pos, st.end, text),
                                dropped: false,
                            });
                        }
                        None => removed.push((st.pos, st.end)),
                    }
                }
            }
        }
        // 模板裡沒有的角色 → 插入
        let len = ct.base.len();
        let tlen = template.len();
        let gap = |p: usize| -> (usize, usize) {
            let g0 = if p == 0 { 0 } else { ct.base_pos[p - 1].1 };
            let g1 = if p >= len { tlen } else { ct.base_pos[p].0 };
            (g0, g1.max(g0))
        };
        for &(role, ms) in wants {
            if have.contains(&role) {
                continue;
            }
            let text = format!("<{}>", fmt_time(ms, omit_hours));
            let (pos, sub) = match role {
                Role::Start(p) => {
                    let (g0, g1) = gap(p);
                    (insert_point(template, g0, g1, Kind::Start), 1)
                }
                Role::End(q) => {
                    let (g0, g1) = gap(q);
                    (insert_point(template, g0, g1, Kind::End), 0)
                }
                Role::Seg(a, b, k) => {
                    let Some(g) = ct.groups.iter().find(|g| g.base == (a, b)) else {
                        continue;
                    };
                    let Some(&(c0, _)) = g.reading_pos.get(k) else {
                        continue;
                    };
                    let g0 = if k == 0 {
                        g.rt_end
                    } else {
                        g.reading_pos[k - 1].1
                    };
                    (insert_point(template, g0, c0.max(g0), Kind::Start), 1)
                }
            };
            items.push(Item {
                role,
                ms,
                key: (pos, 0, sub),
                src: Src::Inserted(pos, text),
                dropped: false,
            });
        }
        items.sort_by_key(|i| i.key);
        // 讀檔時當文字的 `<`：後面插入了時間戳（`>` 會讓它變成標籤）或修正播放器讀不了的寫法時寫成 `&lt;`
        let last_insert = items
            .iter()
            .filter_map(|i| match i.src {
                Src::Inserted(p, _) => Some(p),
                Src::Kept(..) => None,
            })
            .max();
        let lt = ct
            .notes
            .iter()
            .filter_map(|n| match n {
                TextNote::Unclosed(p) => Some(*p),
                _ => None,
            })
            .filter(|&p| fix_player || last_insert.is_some_and(|x| x > p))
            .collect();
        Edits {
            template,
            items,
            removed,
            lt,
        }
    }

    /// 照文件順序的時間戳（拿掉的不算）。
    pub fn items(&self) -> &[Item] {
        &self.items
    }

    /// 拿掉一個時間戳（時間順序限制）。
    pub fn drop(&mut self, idx: usize) {
        self.items[idx].dropped = true;
    }

    pub fn is_dropped(&self, idx: usize) -> bool {
        self.items[idx].dropped
    }

    /// 組成文字。
    pub fn render(&self) -> String {
        // （位置、先後、動作）：0＝插入、1＝取代或拿掉的範圍
        let mut ops: Vec<(usize, u8, u8, usize, String)> = Vec::new();
        for it in &self.items {
            match &it.src {
                Src::Inserted(p, text) if !it.dropped => {
                    ops.push((*p, 0, it.key.2, *p, text.clone()));
                }
                Src::Inserted(..) => {}
                Src::Kept(a, b, text) => {
                    let text = if it.dropped {
                        String::new()
                    } else {
                        text.clone()
                    };
                    ops.push((*a, 1, 0, *b, text));
                }
            }
        }
        for &(a, b) in &self.removed {
            ops.push((a, 1, 0, b, String::new()));
        }
        for &p in &self.lt {
            ops.push((p, 1, 0, p + 1, "&lt;".into()));
        }
        ops.sort_by_key(|o| (o.0, o.1, o.2));
        let t = self.template;
        let mut out = String::with_capacity(t.len() + 32);
        let mut i = 0usize;
        for (a, kind, _, b, text) in ops {
            if a < i {
                continue;
            }
            out.push_str(&t[i..a]);
            i = a;
            if kind == 1 {
                i = b;
                if text.is_empty() {
                    escape_joined_ref(&mut out, &t[i..]);
                }
            }
            out.push_str(&text);
        }
        out.push_str(&t[i..]);
        out
    }
}

/// 拿掉時間戳後，前面的 `&` 會和後面的字接成參照時，把 `&` 寫成 `&amp;`（§6.4 第 3 點）。
fn escape_joined_ref(out: &mut String, rest: &str) {
    let tail_start = out
        .char_indices()
        .rev()
        .take_while(|(_, c)| c.is_ascii_alphanumeric() || *c == '#' || *c == '&')
        .filter(|(_, c)| *c == '&')
        .map(|(k, _)| k)
        .next();
    let Some(amp) = tail_start else {
        return;
    };
    let left_len = out.len() - amp;
    let mut joined = out[amp..].to_string();
    let take = rest
        .char_indices()
        .map(|(k, c)| k + c.len_utf8())
        .take_while(|&k| k <= 40)
        .last()
        .unwrap_or(0);
    joined.push_str(&rest[..take]);
    if char_ref(&joined).is_some_and(|(_, used)| used > left_len) {
        out.replace_range(amp..=amp, "&amp;");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats::vtt_text::parse;

    fn run(t: &str, rubies: &[(usize, usize)], wants: &[(Role, i64)]) -> String {
        let ct = parse(t);
        Edits::new(t, &ct, rubies, wants, true, false).render()
    }

    #[test]
    fn replace_insert_remove() {
        // 值沒變照原文、變了用規格寫法；沒有的插入；不寫的拿掉
        let t = "<c.x>あ<00:01.000>い</c><00:02.5>う";
        let out = run(
            t,
            &[],
            &[
                (Role::Start(1), 1000),
                (Role::End(2), 1800),
                (Role::Start(2), 2000),
            ],
        );
        assert_eq!(out, "<c.x>あ<00:01.000>い</c><00:01.800><00:02.000>う");
        let out = run(t, &[], &[(Role::Start(2), 2600)]);
        assert_eq!(out, "<c.x>あい</c><00:02.600>う");
    }

    #[test]
    fn ruby_positions() {
        // 單位的開始放在 `</ruby>` 之後；讀音段的開始放在 `<rt>` 裡那一段之前
        let t = "<ruby>漢<rt>かん</rt></ruby>字";
        let out = run(
            t,
            &[(0, 1)],
            &[(Role::Start(1), 3000), (Role::Seg(0, 1, 1), 2000)],
        );
        assert_eq!(out, "<ruby>漢<rt>か<00:02.000>ん</rt></ruby><00:03.000>字");
        // 親文字尾的明寫結束：不是最後一組時在那一組的 `</rt>` 之後
        let t = "<ruby>漢<rt>かん</rt>字<rt>じ</rt></ruby>";
        let out = run(
            t,
            &[(0, 1), (1, 2)],
            &[(Role::End(1), 1500), (Role::Start(1), 2000)],
        );
        assert_eq!(
            out,
            "<ruby>漢<rt>かん</rt><00:01.500><00:02.000>字<rt>じ</rt></ruby>"
        );
    }

    #[test]
    fn unclosed_and_refs() {
        // 插入點之前有當文字的 `<`：寫成 `&lt;`
        let out = run("a < b", &[], &[(Role::Start(4), 1000)]);
        assert_eq!(out, "a &lt; <00:01.000>b");
        // 拿掉時間戳後 `&` 會和後面接成參照：寫成 `&amp;`
        let out = run("x&am<00:01.000>p;y", &[], &[]);
        assert_eq!(out, "x&amp;amp;y");
    }
}
