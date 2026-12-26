//! Studio Rust 版右欄的「屬性」分頁（studio-ui §1.3；Qt 版 `apps/karastella_studio/panels.py` 的 `PropertiesPanel`）。
//! 畫面在 `ui/propspanel.slint`，資料經 `StudioProps` 給。
//!
//! - 選到的那一站：時間（可以直接打，Enter 套用、清空＝清除時間）、結束、讀音、演唱者（可以複選）、聲部、強調、行標記、配對。
//!   改的動作和選單的指令走同一條路（時間是 `tag.setTo:`／`tag.clear`、標註是 [`crate::studio_singers::Marks`]）。
//! - 自己沒標聲部、軌有預設聲部時另外寫「伴唱（軌的預設）」（studio-ui §1.9）。
//! - 假名行的站只寫位置：時間在時間軸與讀音行打點改。沒有選取時寫專案資訊（音檔、長度、輸出裝置與校正值）。

use std::cell::RefCell;
use std::rc::Rc;

use karastella_core::edit::groups::RowKind;
use karastella_core::edit::selection::Station;
use karastella_core::edit::session::Session;
use karastella_core::ir::Id;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::studio_table::time_text;
use crate::studio_tracks::{PARTS, part_text};

fn t(s: &str) -> String {
    crate::plain(&crate::tc("Panels", "", s))
}

/// 欄位的值（畫面要的）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Props {
    pub place: String,
    /// 有沒有欄位（沒有選取、假名行的站沒有）
    pub form: bool,
    pub time: String,
    pub end: String,
    pub reading: String,
    /// 可以標註嗎（翻譯、羅馬字的行不標）
    pub marks: bool,
    /// （演唱者, 名稱, 勾著沒；None＝有的有、有的沒有）
    pub singers: Vec<(Id, String, Option<bool>)>,
    /// [`PARTS`] 的第幾個；None＝好幾種
    pub part: Option<usize>,
    pub part_note: String,
    pub emphasis: Option<bool>,
    pub end_mark: Option<bool>,
    pub info_mark: Option<bool>,
    pub pair: String,
}

/// 選到的那一站的時間（「設定時間…」預填；沒有時間時是空的）。假名行上的站，屬性分頁不列欄位，這裡照樣讀得到。
#[must_use]
pub fn station_text(s: &Session) -> String {
    match s.selection().station {
        Station::Reading(_) | Station::ReadingEnd | Station::Kana(_) | Station::KanaEnd => {
            s.selection_time().map(time_text).unwrap_or_default()
        }
        _ => of(s).time,
    }
}

/// 照目前的選取算欄位。
#[must_use]
pub fn of(s: &Session) -> Props {
    let nothing = || Props {
        place: t("未選取：專案資訊"),
        ..Props::default()
    };
    let sel = s.selection();
    let Some((track, line)) = sel.line else {
        return nothing();
    };
    let Some(v) = s.row_of(track, line).and_then(|r| s.row_view(r)) else {
        return nothing();
    };
    let n = v.number.to_string();
    let head = |src: &str| crate::tf("Panels", src, &[&n]);
    let (place, time, end, reading) = match sel.station {
        Station::Unit(k) if k < v.units.len() => {
            let u = &v.units[k];
            // 結束沒有另外存時＝下一個單位的開始（最後一個是行尾）
            let end = u
                .end
                .or_else(|| v.units.get(k + 1).map_or(v.end, |next| next.start));
            (
                crate::tf(
                    "Panels",
                    "第 {0} 行第 {1} 個單位「{2}」",
                    &[&n, &(k + 1).to_string(), &u.text],
                ),
                u.start,
                end,
                u.reading.clone(),
            )
        }
        Station::End | Station::KanaEnd => (head("第 {0} 行的行尾"), v.end, None, None),
        Station::Reading(_) | Station::ReadingEnd | Station::Kana(_) => {
            return Props {
                place: head("第 {0} 行的假名行"),
                ..Props::default()
            };
        }
        _ => (head("第 {0} 行的行頭"), v.head, None, None),
    };
    let state = s.mark_state();
    let names = s.singers();
    let singers = state
        .iter()
        .flat_map(|st| &st.singers)
        .filter_map(|(id, on)| {
            let x = names.iter().find(|x| x.id == *id)?;
            Some((*id, x.name.clone(), *on))
        })
        .collect();
    let own = state.as_ref().map(|st| st.part);
    let default_part = s
        .document()
        .tracks
        .iter()
        .find(|x| x.id == track)
        .and_then(|x| x.default_part);
    let part_note = match own {
        Some(None) => t("（多種）"),
        Some(Some(None)) => default_part
            .map(|p| crate::tf("Panels", "{0}（軌的預設）", &[&part_text(Some(p))]))
            .unwrap_or_default(),
        _ => String::new(),
    };
    let pair = if matches!(v.kind, RowKind::Main) {
        "—".to_string()
    } else {
        pair_number(s, track, line).map_or_else(
            || t("不配對"),
            |k| {
                crate::tf(
                    "Panels",
                    "第 {0} 行（若要變更，請使用「配對到行…」）",
                    &[&k.to_string()],
                )
            },
        )
    };
    let shown = |ms: Option<i64>| ms.map_or_else(|| "—".to_string(), time_text);
    Props {
        place,
        form: true,
        time: time.map(time_text).unwrap_or_default(),
        end: shown(end),
        reading: reading
            .filter(|x| !x.is_empty())
            .unwrap_or_else(|| "—".into()),
        marks: state.is_some(),
        singers,
        part: own.map_or(Some(0), |p| {
            p.map(|p| PARTS.iter().position(|x| *x == p).unwrap_or(0))
        }),
        part_note,
        emphasis: state.as_ref().map_or(Some(false), |x| x.emphasis),
        end_mark: state.as_ref().map_or(Some(false), |x| x.end),
        info_mark: state.as_ref().map_or(Some(false), |x| x.info),
        pair,
    }
}

/// 這一行配對到主歌詞的第幾行（歌詞表上的行號）；沒有配對時 None。
fn pair_number(s: &Session, track: Id, line: Id) -> Option<usize> {
    let doc = s.document();
    let main = doc
        .tracks
        .iter()
        .find(|x| x.id == track)?
        .lines
        .iter()
        .find(|x| x.id == line)?
        .pair?;
    let row = s.row_of(doc.main_track()?.id, main)?;
    s.row_view(row).map(|v| v.number)
}

/// 固定的字。
pub fn texts(g: &crate::StudioProps<'_>) {
    let list = |v: Vec<String>| {
        ModelRc::new(VecModel::from(
            v.into_iter().map(SharedString::from).collect::<Vec<_>>(),
        ))
    };
    g.set_labels(list(
        [
            "時間(&M)：",
            "結束：",
            "讀音：",
            "演唱者：",
            "聲部(&P)：",
            "行標記：",
            "配對：",
        ]
        .iter()
        .map(|x| t(x))
        .collect(),
    ));
    g.set_time_hint(t("沒有時間").into());
    g.set_parts(list(PARTS.iter().map(|p| part_text(*p)).collect()));
    g.set_mark_texts(list(
        ["強調(&E)", "結尾標記(&D)", "資訊行(&I)"]
            .iter()
            .map(|x| t(x))
            .collect(),
    ));
}

/// 把值填進畫面。`project`：沒有選取時的專案資訊；`time_enabled`：現在能不能改時間。
pub fn fill(g: &crate::StudioProps<'_>, p: &Props, project: &str, time_enabled: bool, font: &str) {
    g.set_place(p.place.as_str().into());
    g.set_project(if p.form { "" } else { project }.into());
    g.set_form(p.form);
    g.set_time_enabled(time_enabled);
    g.set_marks_enabled(p.marks);
    g.set_time(p.time.as_str().into());
    g.set_end(p.end.as_str().into());
    g.set_reading(p.reading.as_str().into());
    g.set_font(font.into());
    g.set_singers(ModelRc::new(VecModel::from(
        p.singers
            .iter()
            .map(|(_, name, on)| crate::PropSinger {
                name: name.as_str().into(),
                on: *on == Some(true),
                mixed: on.is_none(),
            })
            .collect::<Vec<_>>(),
    )));
    g.set_part_index(p.part.and_then(|i| i32::try_from(i).ok()).unwrap_or(-1));
    g.set_part_note(p.part_note.as_str().into());
    g.set_emphasis(p.emphasis == Some(true));
    g.set_emphasis_mixed(p.emphasis.is_none());
    g.set_end_mark(p.end_mark == Some(true));
    g.set_end_mixed(p.end_mark.is_none());
    g.set_info_mark(p.info_mark == Some(true));
    g.set_info_mixed(p.info_mark.is_none());
    g.set_pair(p.pair.as_str().into());
}

/// 主視窗交給面板的東西。
pub struct Host {
    pub with_session: crate::studio_tidy::WithSession,
    /// 打點模式中（不能改時間；標註照樣可以標）
    pub tapping: Rc<dyn Fn() -> bool>,
    /// 原始碼模式中（文件要等切回來才讀回：這時改的會被蓋掉，整頁都不能改）
    pub source: Rc<dyn Fn() -> bool>,
    /// 第幾份文件、第幾個音檔（換了就變）
    pub epoch: Rc<dyn Fn() -> u64>,
    /// 沒有選取時的專案資訊
    pub project: Rc<dyn Fn() -> String>,
    /// 歌詞的字型（目前選到的那條軌）
    pub font: Rc<dyn Fn() -> String>,
    /// 執行一個指令（改時間；和按選單同一條路）
    pub command: Rc<dyn Fn(&str)>,
    pub marks: Rc<crate::studio_singers::Marks>,
    pub status: Rc<dyn Fn(&str)>,
    /// 焦點回歌詞表
    pub leave: Rc<dyn Fn()>,
}

/// 屬性分頁（主視窗一個）。
pub struct Panel {
    host: Host,
    ui: slint::Weak<crate::StudioWindow>,
    /// 上次填的（一樣就不重填：正在打的字不會被蓋掉）
    shown: RefCell<Option<Shown>>,
    /// 上次看的時候文件、選取、能不能改是什麼（沒變就不必重算）
    seen: RefCell<Option<(u64, String, bool, bool)>>,
}

/// 填進畫面的：（欄位, 沒有選取時的專案資訊, 能不能改時間, 能不能標註）。
type Shown = (Props, String, bool, bool);

impl Panel {
    pub fn new(host: Host, ui: &crate::StudioWindow) -> Rc<Panel> {
        let g = ui.global::<crate::StudioProps>();
        texts(&g);
        let panel = Rc::new(Panel {
            host,
            ui: ui.as_weak(),
            shown: RefCell::new(None),
            seen: RefCell::new(None),
        });
        let w = Rc::downgrade(&panel);
        g.on_time_accepted(move |text| {
            if let Some(p) = w.upgrade() {
                p.set_time(&text);
            }
        });
        let w = Rc::downgrade(&panel);
        g.on_singer(move |i| {
            let Some(p) = w.upgrade() else { return };
            let id = p.shown.borrow().as_ref().and_then(|(x, ..)| {
                usize::try_from(i)
                    .ok()
                    .and_then(|i| x.singers.get(i))
                    .map(|x| x.0)
            });
            if let Some(id) = id
                && !(p.host.source)()
            {
                p.host.marks.toggle_singer(id);
            }
            p.again();
        });
        let w = Rc::downgrade(&panel);
        g.on_part(move |i| {
            let Some(p) = w.upgrade() else { return };
            if let Some(part) = usize::try_from(i).ok().and_then(|i| PARTS.get(i))
                && !(p.host.source)()
            {
                p.host.marks.set_part(*part);
            }
            p.again();
        });
        let w = Rc::downgrade(&panel);
        g.on_mark(move |i| {
            let Some(p) = w.upgrade() else { return };
            let id = match i {
                0 => "lyric.mark.emphasis",
                1 => "lyric.mark.ending",
                _ => "lyric.mark.info",
            };
            if !(p.host.source)() {
                p.host.marks.run(id);
            }
            p.again();
        });
        let w = Rc::downgrade(&panel);
        g.on_leave(move || {
            if let Some(p) = w.upgrade() {
                p.take_back();
                p.again();
                (p.host.leave)();
            }
        });
        // 離開時間欄：打了沒按 Enter 的不算，回到目前的時間（狀態列說一聲）
        let w = Rc::downgrade(&panel);
        g.on_time_left(move || {
            if let Some(p) = w.upgrade() {
                p.warn_dropped();
                p.again();
            }
        });
        panel
    }

    /// 打的時間：空的＝清除時間；看不懂的寫在狀態列、欄位回到原本的時間。
    fn set_time(&self, text: &str) {
        let text = text.trim();
        self.take_back();
        if (self.host.source)() || (self.host.tapping)() {
            // 這時不能改：欄位回到目前的時間
        } else if text.is_empty() {
            (self.host.command)("tag.clear");
        } else if let Some(ms) = crate::studio_transform::parse_time(text) {
            (self.host.command)(&format!("{SET_TO}{}", ms.max(0)));
        } else {
            (self.host.status)(&crate::tf("Panels", "不是有效的時間：{0}", &[text]));
        }
        self.again();
    }

    /// 儲存、匯出、關閉、進打點模式之前：時間欄打了、還沒按 Enter 的，看得懂就套用（同按 Enter）。空的、看不懂的回到目前的時間並
    /// 說一聲，回 false＝那件事這次不做（做了的話，說明馬上被「已儲存」蓋掉）。
    pub fn finish(&self) -> bool {
        let Some(ui) = self.ui.upgrade() else {
            return true;
        };
        let typed = ui.global::<crate::StudioProps>().get_time();
        let typed = typed.trim();
        let shown = (self.shown.borrow().as_ref())
            .filter(|x| x.0.form && x.0.time != typed)
            .map(|x| x.0.time.clone());
        let Some(shown) = shown else { return true };
        let parse = crate::studio_transform::parse_time;
        let ms = parse(typed);
        if ms.is_some() && ms == parse(&shown) {
            // 同一個時間換個寫法（1.5 與 00:01.500）
            self.take_back();
            self.again();
            return true;
        }
        if ms.is_some() && !(self.host.source)() && !(self.host.tapping)() {
            // 核心不收（狀態列寫了原因）：文件沒有變
            let revision = || {
                let mut now = 0;
                (self.host.with_session)(&mut |s: &mut Session| now = s.revision());
                now
            };
            let from = revision();
            self.set_time(typed);
            return revision() != from;
        }
        self.warn_dropped();
        self.again();
        if ms.is_none() && !typed.is_empty() {
            (self.host.status)(&crate::tf("Panels", "不是有效的時間：{0}", &[typed]));
        }
        false
    }

    /// 時間欄裡打了、還沒按 Enter 的字收回成填進去的那個；和原本不同時回 true。
    fn take_back(&self) -> bool {
        let Some(ui) = self.ui.upgrade() else {
            return false;
        };
        let g = ui.global::<crate::StudioProps>();
        let typed = g.get_time();
        let Some(time) = (self.shown.borrow().as_ref())
            .filter(|x| x.0.form && x.0.time != typed.trim())
            .map(|x| x.0.time.clone())
        else {
            return false;
        };
        g.set_time(time.as_str().into());
        true
    }

    /// 打的時間沒按 Enter 就要被蓋掉：在狀態列說沒有變更。
    fn warn_dropped(&self) {
        if self.take_back() {
            (self.host.status)(&crate::tc(
                "Panels",
                "",
                "時間沒有變更。輸入後請按 Enter 套用。",
            ));
        }
    }

    /// 不管有沒有變都照目前的文件重填（畫面上的勾、打的字先變了，文件不一定照著改）。
    fn again(&self) {
        *self.shown.borrow_mut() = None;
        *self.seen.borrow_mut() = None;
        self.refresh();
    }

    /// 每一格都叫：文件、選取、音檔都沒變就什麼都不算；值一樣就不重填。
    pub fn refresh(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let (tapping, source) = ((self.host.tapping)(), (self.host.source)());
        let mut place = String::new();
        let has = (self.host.with_session)(&mut |s: &mut Session| {
            place = format!(
                "{}|{:?}|{:?}|{:?}",
                s.revision(),
                s.selection(),
                s.range(),
                s.segment_spans()
            );
        });
        // 沒有選取時寫的是專案資訊（裝置會換），那時照舊每次算
        let form = self.shown.borrow().as_ref().is_some_and(|x| x.0.form);
        let seen = ((self.host.epoch)(), place, tapping, source);
        if has && form && self.seen.borrow().as_ref() == Some(&seen) {
            return;
        }
        *self.seen.borrow_mut() = Some(seen);
        let mut got = None;
        let has = (self.host.with_session)(&mut |s: &mut Session| {
            got = Some((of(s), s.read_only().is_some()));
        });
        let (p, locked) = got.filter(|_| has).unwrap_or_else(|| {
            (
                Props {
                    place: t("未選取：專案資訊"),
                    ..Props::default()
                },
                true,
            )
        });
        // 有欄位時不寫專案資訊：音檔載好、換裝置時不必重填
        let project = if p.form {
            String::new()
        } else {
            (self.host.project)()
        };
        let now = (
            p,
            project,
            !locked && !tapping && !source,
            !locked && !source,
        );
        if self.shown.borrow().as_ref() == Some(&now) {
            return;
        }
        // 換了選取或進打點模式，比焦點離開早到：打到一半的字也是在這裡被蓋掉
        self.warn_dropped();
        let g = ui.global::<crate::StudioProps>();
        fill(&g, &now.0, &now.1, now.2, &(self.host.font)());
        g.set_marks_enabled(now.0.marks && now.3);
        *self.shown.borrow_mut() = Some(now);
    }
}

/// 把選到的那一站設成這個時間（接著寫毫秒；屬性分頁打的時間，不是選單的指令）。
pub const SET_TO: &str = "tag.setTo:";

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use karastella_core::edit::actions::TimeAction;
    use karastella_core::edit::selection::Selection;

    fn session() -> Session {
        crate::studio_tidy::session_of(
            "[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>\n[00:03.00]<00:03.00>う<00:04.00>\n",
        )
        .expect("開得起來")
    }

    #[test]
    fn fields_follow_the_selected_station() {
        let mut s = session();
        let (t0, l0) = {
            let tr = &s.document().tracks[0];
            (tr.id, tr.lines[0].id)
        };
        s.select(Selection::at(t0, l0, Station::Unit(0)));
        let p = of(&s);
        assert!(p.form && p.marks);
        assert_eq!(p.time, time_text(1_000));
        // 結束沒有另外存：下一個單位的開始
        assert_eq!(p.end, time_text(1_500));
        assert_eq!(p.reading, "—");
        assert_eq!(p.part, Some(0));
        assert_eq!(p.emphasis, Some(false));
        s.select(Selection::at(t0, l0, Station::End));
        assert_eq!(of(&s).time, time_text(2_000));
        s.select(Selection::at(t0, l0, Station::Head));
        assert_eq!(of(&s).time, time_text(1_000));
    }

    #[test]
    fn set_time_starts_from_the_time_of_a_kana_station_too() {
        let mut s = crate::studio_tidy::session_of(
            "[00:01.00]漢<00:01.40>字<00:01.80>です<00:02.20>\n@Ruby1=漢,か[00:00.20]ん\n",
        )
        .expect("開得起來");
        let (t0, l0) = {
            let tr = &s.document().tracks[0];
            (tr.id, tr.lines[0].id)
        };
        s.select(Selection::at(t0, l0, Station::Unit(1)));
        assert_eq!(station_text(&s), time_text(1_400));
        // 「か」「ん」兩站；屬性分頁沒有欄位，設定時間照樣有原本的時間
        s.select(Selection::at(t0, l0, Station::Kana(1)));
        assert_eq!(of(&s).time, "");
        assert_eq!(station_text(&s), time_text(1_200));
        s.select(Selection::at(t0, l0, Station::KanaEnd));
        assert_eq!(station_text(&s), time_text(2_200));
    }

    #[test]
    fn mixed_marks_and_the_track_default_are_told_apart() {
        use karastella_core::ir::Part;
        let mut s = session();
        let (t0, l0) = {
            let tr = &s.document().tracks[0];
            (tr.id, tr.lines[0].id)
        };
        s.select(Selection::at(t0, l0, Station::Unit(0)));
        s.set_part(Some(Part::Backing)).unwrap();
        assert_eq!(PARTS[of(&s).part.unwrap()], Some(Part::Backing));
        s.toggle_emphasis().unwrap();
        // 選兩個單位：一個有、一個沒有
        s.select(Selection::at(t0, l0, Station::Unit(1)));
        s.select_to(Selection::at(t0, l0, Station::Unit(0)));
        let p = of(&s);
        assert_eq!(p.part, None);
        assert_eq!(p.part_note, t("（多種）"));
        assert_eq!(p.emphasis, None);
    }

    #[test]
    fn nothing_selected_shows_the_project_instead_of_fields() {
        let mut s = session();
        s.select(Selection::default());
        let p = of(&s);
        assert!(!p.form);
        assert_eq!(p.place, t("未選取：專案資訊"));
    }

    /// 時間欄打了沒按 Enter：離開或換了選取都不算，但要說一聲；按 Enter、Esc、沒改過的不說。
    #[test]
    fn a_dropped_time_is_reported() {
        i_slint_backend_testing::init_no_event_loop();
        let ui = crate::StudioWindow::new().unwrap();
        let s = Rc::new(RefCell::new(session()));
        let (t0, l0) = {
            let s = s.borrow();
            let tr = &s.document().tracks[0];
            (tr.id, tr.lines[0].id)
        };
        s.borrow_mut()
            .select(Selection::at(t0, l0, Station::Unit(0)));
        let said = Rc::new(std::cell::Cell::new(0));
        let with: crate::studio_tidy::WithSession = {
            let s = s.clone();
            Rc::new(move |f| {
                f(&mut s.borrow_mut());
                true
            })
        };
        let (s2, said2) = (s.clone(), said.clone());
        let panel = Panel::new(
            Host {
                with_session: with.clone(),
                tapping: Rc::new(|| false),
                source: Rc::new(|| false),
                epoch: Rc::new(|| 1),
                project: Rc::new(String::new),
                font: Rc::new(String::new),
                command: Rc::new(move |id| {
                    let eff = id.strip_prefix(SET_TO).unwrap().parse().unwrap();
                    let station = Station::Unit(0);
                    s2.borrow_mut()
                        .apply_time(TimeAction::Set { station, eff })
                        .unwrap();
                }),
                marks: crate::studio_singers::Marks::new(crate::studio_singers::Host {
                    with_session: with,
                    changed: Rc::new(|| {}),
                    status: Rc::new(|_| {}),
                    singers: Rc::new(karastella_core::display::Singers::default),
                }),
                status: Rc::new(move |m| {
                    assert_eq!(m, t("時間沒有變更。輸入後請按 Enter 套用。"));
                    said2.set(said2.get() + 1);
                }),
                leave: Rc::new(|| {}),
            },
            &ui,
        );
        panel.refresh();
        let g = ui.global::<crate::StudioProps>();
        assert_eq!(g.get_time(), time_text(1_000));

        g.invoke_time_left();
        assert_eq!(said.get(), 0, "沒改過");
        g.set_time("00:01.200".into());
        g.invoke_time_left();
        assert_eq!((said.get(), g.get_time().as_str()), (1, "00:01.000"));
        // 換了選取比焦點離開早到：只說一次
        g.set_time("00:01.200".into());
        s.borrow_mut()
            .select(Selection::at(t0, l0, Station::Unit(1)));
        panel.refresh();
        g.invoke_time_left();
        assert_eq!((said.get(), g.get_time().as_str()), (2, "00:01.500"));
        // Esc、Enter
        g.set_time("00:01.600".into());
        g.invoke_leave();
        g.invoke_time_left();
        assert_eq!((said.get(), g.get_time().as_str()), (2, "00:01.500"));
        s.borrow_mut()
            .select(Selection::at(t0, l0, Station::Unit(0)));
        panel.refresh();
        g.set_time("00:01.200".into());
        g.invoke_time_accepted("00:01.200".into());
        g.invoke_time_left();
        assert_eq!((said.get(), g.get_time().as_str()), (2, "00:01.200"));
        // 儲存、關閉之前：看得懂的套用；空的不算、說一聲，那件事先不做
        for (typed, time, go, told) in [
            ("00:01.300", "00:01.300", true, 2),
            ("1.3", "00:01.300", true, 2),
            ("", "00:01.300", false, 3),
            ("00:01.250", "00:01.250", true, 3),
        ] {
            g.set_time(typed.into());
            assert_eq!(panel.finish(), go, "{typed}");
            assert!(panel.finish(), "再按一次就做");
            g.invoke_time_left();
            assert_eq!((said.get(), g.get_time().as_str()), (told, time), "{typed}");
        }
    }
}
