//! ルビ的位置（PV-83）。Qt 版 `apps/karastella_qt/render/WipeLine.qml` 的 `layoutRuby` 的 Rust 版，規則相同。
//! 只做幾何：各段的寬度與親文字的範圍（像素）由介面框架量好交進來。
//!
//! - 位置：親文字範圍的正中間；比前一份ルビ的結尾早時往右推；不超出整行的左緣（凸到左邊外面時，凸出去的那一段會落在
//!   已唱那一層的裁切框裡、還沒唱就顯示成已唱，視窗邊上的也會被裁掉——）。
//! - 不超出整行的右緣：從最後一段往前推回來（前一段擋到就一起推）；ルビ整體比整行還寬、推回來會超出左緣時照原樣。

/// 一份ルビ：親文字的範圍（像素，含頭不含尾）與各段的寬度（像素）。
#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    pub x0: f64,
    pub x1: f64,
    pub widths: Vec<f64>,
}

/// 排好的結果：每一段的左緣（照 `spans` 與各段的順序攤平）與ルビ那一條的寬度（至少是整行的寬度）。
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub xs: Vec<f64>,
    pub extent: f64,
}

pub fn layout(spans: &[Span], line_width: f64) -> Placed {
    let mut xs = Vec::new();
    let mut ws = Vec::new();
    let mut prev_end = 0.0_f64;
    for sp in spans {
        let total: f64 = sp.widths.iter().sum();
        let mut x = ((sp.x0 + sp.x1) / 2.0 - total / 2.0).max(prev_end);
        for &w in &sp.widths {
            xs.push(x);
            ws.push(w);
            x += w;
        }
        prev_end = x;
    }
    if prev_end > line_width && !xs.is_empty() {
        let mut limit = line_width;
        let mut moved = vec![0.0; xs.len()];
        for j in (0..xs.len()).rev() {
            let nx = xs[j].min(limit - ws[j]);
            moved[j] = nx;
            limit = nx;
        }
        if moved[0] >= 0.0 {
            xs = moved;
            prev_end = line_width;
        }
    }
    Placed {
        xs,
        extent: line_width.max(prev_end),
    }
}

/// 一列的幾何（框架無關；量字交給呼叫端）：各單位的寬、各段讀音（照單位、ルビ、段的順序攤平）的左緣與寬、ルビ那一條的寬。
#[derive(Clone, Debug, PartialEq)]
pub struct RowGeometry {
    /// 各單位的寬（像素）；有一段量不出來時 None（呼叫端照介面框架自己的寬）。
    pub unit_widths: Vec<Option<f64>>,
    /// 各段讀音：（左緣, 寬）。
    pub segs: Vec<(f64, f64)>,
    pub extent: f64,
}

/// 量一段字：（字型種類, 文字, 字級像素, 字距像素）→ 寬（像素）；量不出來回 None。
/// 量字：（文字系統的字型, 文字, 字級 px, 字距 px, 字重 100～900）→ 寬（px）。字重要照實際畫的那個字型檔量
/// （粗體的比例字比較寬）。
pub type WidthOf<'a> =
    dyn FnMut(karastella_core::fontrun::Font, &str, f64, f64, u16) -> Option<f64> + 'a;

/// 排一列的ルビ（Qt 版 `layoutRuby` 前半：照主歌詞量好的位置算每份ルビ蓋到的範圍、各段的寬，再交給 [`layout`]）。
/// `body`、`ruby`：（字級像素, 字距像素, 字重）。讀音的位置是這一列文字接起來的 UTF-16 碼元位置（顯示視圖的 `from`／`to`）。
/// `scale`：每個單位的字級倍數（標成伴唱、強調的字，PV-570；其他是 1）。
pub fn place_row(
    row: &karastella_core::display::Row,
    body: (f64, f64, u16),
    ruby: (f64, f64, u16),
    scale: &dyn Fn(&karastella_core::display::Unit) -> f64,
    width_of: &mut WidthOf<'_>,
) -> Option<RowGeometry> {
    // 每個 UTF-16 碼元位置的左緣（量不出來的字就整列放棄：交給介面框架照舊排）
    let mut pos_x: Vec<f64> = vec![0.0];
    let mut unit_widths = Vec::with_capacity(row.units.len());
    let mut x = 0.0;
    // 相鄰兩字（同一個字型）的成對字距：「兩字」的寬減掉兩個單字的寬，加在後一個字前面。段內畫面本來就有字距調整；
    // 段與段的交界也加（每一段的位置是這裡決定的），切開畫和整句畫的字間一樣（沒算時含「y,」這類字對的段
    // 量得比畫的寬，英文空隙忽大忽小）
    let mut prev: Option<(karastella_core::fontrun::Font, char, f64, f64)> = None;
    for u in &row.units {
        let start = x;
        let k = scale(u);
        let (px, gap) = (body.0 * k, body.1 * k);
        for run in &u.runs {
            for ch in run.text.chars() {
                let mut buf = [0u8; 4];
                let w = width_of(run.font, ch.encode_utf8(&mut buf), px, gap, body.2)?;
                if let Some((f, p, pw, pk)) = prev
                    && f == run.font
                    && pk == k
                {
                    let pair: String = [p, ch].iter().collect();
                    let both = width_of(run.font, &pair, px, gap, body.2)?;
                    // 字距（gap）兩字各算一次，單字也各算一次，所以相減後只剩成對字距
                    x += both - pw - w;
                }
                x += w;
                prev = Some((run.font, ch, w, k));
                for _ in 0..ch.len_utf16() {
                    pos_x.push(x);
                }
            }
        }
        unit_widths.push(Some(x - start));
    }
    let at = |i: usize| pos_x.get(i).copied().unwrap_or(x);
    let mut spans = Vec::new();
    for u in &row.units {
        for rb in &u.ruby {
            let font = rb
                .runs
                .first()
                .map_or(karastella_core::fontrun::Font::Other, |r| r.font);
            let mut widths = Vec::with_capacity(rb.segs.len());
            for g in &rb.segs {
                widths.push(width_of(font, &g.text, ruby.0, ruby.1, ruby.2)?);
            }
            spans.push(Span {
                x0: at(rb.from),
                x1: at(rb.to),
                widths,
            });
        }
    }
    let placed = layout(&spans, x);
    let ws: Vec<f64> = spans
        .iter()
        .flat_map(|s| s.widths.iter().copied())
        .collect();
    Some(RowGeometry {
        unit_widths,
        segs: placed.xs.into_iter().zip(ws).collect(),
        extent: placed.extent,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sp(x0: f64, x1: f64, widths: &[f64]) -> Span {
        Span {
            x0,
            x1,
            widths: widths.to_vec(),
        }
    }

    #[test]
    fn centered_over_the_base_text() {
        // 親文字 0～40，兩段各 10 → 從 10 開始
        let p = layout(&[sp(0.0, 40.0, &[10.0, 10.0])], 100.0);
        assert_eq!(p.xs, [10.0, 20.0]);
        assert_eq!(p.extent, 100.0);
    }

    #[test]
    fn pushed_right_when_it_would_overlap_the_previous_one() {
        // 第一份 0～20 上放 40 寬 → 不超出左緣，從 0 開始到 40；第二份 20～40 置中會從 20 開始，被推到 40
        let p = layout(&[sp(0.0, 20.0, &[40.0]), sp(20.0, 40.0, &[10.0])], 100.0);
        assert_eq!(p.xs, [0.0, 40.0]);
    }

    #[test]
    fn pulled_back_inside_the_right_edge() {
        // 整行 50；最後一份置中會到 60 → 往回推，前面擋到的一起推
        let p = layout(&[sp(20.0, 30.0, &[20.0]), sp(40.0, 50.0, &[20.0])], 50.0);
        assert_eq!(p.xs, [10.0, 30.0]);
        assert_eq!(p.extent, 50.0);
    }

    #[test]
    fn wider_than_the_whole_line_stays_as_is() {
        // 整行 20、ルビ 30：推回來會超出左緣 → 照原樣，寬度跟著變大
        let p = layout(&[sp(0.0, 20.0, &[30.0])], 20.0);
        assert_eq!(p.xs, [0.0]);
        assert_eq!(p.extent, 30.0);
    }

    #[test]
    fn nothing_to_place() {
        let p = layout(&[], 80.0);
        assert!(p.xs.is_empty());
        assert_eq!(p.extent, 80.0);
    }

    #[test]
    fn a_row_is_measured_and_its_ruby_placed() {
        use karastella_core::display::{Display, Options};
        use karastella_core::formats::{FormatId, read::ReadOptions, read_as};
        use karastella_core::project::ReadingDisplay;
        let lrc = "@Ruby1=言葉,ことば
[00:01.00]<00:01.00>言<00:01.50>葉<00:02.00>だ<00:02.50>
";
        let doc = read_as(FormatId::A2, lrc.as_bytes(), &ReadOptions::default())
            .expect("A2")
            .expect("讀檔")
            .document;
        let d = Display::build(
            &doc,
            &Options {
                reading: ReadingDisplay::Ruby,
                ..Options::default()
            },
        );
        let scene = d.scene_at(1_200);
        let row = scene
            .rows
            .iter()
            .find(|r| r.role == "main")
            .expect("主歌詞");
        let mut w = |_f, t: &str, px: f64, _sp: f64, _wt: u16| Some(t.chars().count() as f64 * px);
        let one = |_: &karastella_core::display::Unit| 1.0;
        let g = place_row(row, (48.0, 0.0, 400), (24.0, 0.0, 400), &one, &mut w).expect("量得出來");
        assert_eq!(g.unit_widths, vec![Some(48.0), Some(48.0), Some(48.0)]);
        // 「ことば」三個假名 72 px，蓋在「言葉」（0～96）的正中間：從 12 開始
        let total: f64 = g.segs.iter().map(|s| s.1).sum();
        assert_eq!(total, 72.0);
        assert_eq!(g.segs[0].0, 12.0);
        // 有一個單位縮小：只有它變窄，後面的跟著往左（ルビ照新的位置置中）
        let small =
            |u: &karastella_core::display::Unit| if u.runs[0].text == "言" { 0.5 } else { 1.0 };
        let s =
            place_row(row, (48.0, 0.0, 400), (24.0, 0.0, 400), &small, &mut w).expect("量得出來");
        assert_eq!(s.unit_widths, vec![Some(24.0), Some(48.0), Some(48.0)]);
        assert_eq!(s.segs[0].0, 0.0);
        // 量不出來的字：整列放棄
        let mut none = |_f, _t: &str, _px: f64, _sp: f64, _wt: u16| None;
        assert!(place_row(row, (48.0, 0.0, 400), (24.0, 0.0, 400), &one, &mut none).is_none());
    }
}
