//! 量字：直接讀字型檔的表格（`read-fonts`，核心已經用的同一版）——字寬（`cmap`＋`hmtx`）、
//! 上下緣（`OS/2`，照 Windows 的文字引擎；沒有才用 `hhea`）。ルビ的排法（[`crate::ruby`]）要各段的寬，列高要上下緣；Slint 沒有讓 Rust 量字的介面。
//!
//! - 字距調整（kerning）：照 `GPOS` 的 `kern` 功能裡的成對字距（PairPos）算一段字裡相鄰兩字的調整（[`Metrics::kern`]；
//!   只看預設值）。畫面每段各自畫、段內有字距調整：沒算時含「y,」這類字對的段量得比畫的寬，下一段被推遠（英文空隙忽大忽小）。
//!   合字不算（中日文幾乎沒有）。
//! - 字型檔的位元組由介面框架給（Slint：它字型集合裡那個字型家族的預設字型）；TTC 照索引取。
//! - 字型裡沒有的字回 None（呼叫端照備援字型或估算處理）。
//! - 可變字型（`fvar`）：[`Metrics::with_weight`] 照字重換成座標，字寬加上 `HVAR` 的變化量。只量預設字重的話，
//!   明體包的拉丁字型（可變字型）用 900 畫時字會比量的寬，英文單字被時間標籤切開時後一段疊在前一段上。

use std::collections::HashMap;
use std::sync::Arc;

use read_fonts::tables::gpos::{PairPos, PositionSubtables};
use read_fonts::types::{F2Dot14, Fixed, GlyphId, GlyphId16, Tag};
use read_fonts::{FontRef, TableProvider};

/// 字型檔的位元組：介面框架已經開好的那一份（檔案對應或記憶體），大家共用、不複製——一個明體檔有十幾到四十幾 MB。
pub type FontData = Arc<dyn AsRef<[u8]> + Send + Sync>;

/// 一個字型的度量（單位：em；乘上字級的像素就是像素）。
#[derive(Clone)]
pub struct Metrics {
    data: FontData,
    index: u32,
    upem: f64,
    /// 上緣（正）、下緣（正值，往下）、行距（em）。
    pub ascent: f64,
    pub descent: f64,
    pub line_gap: f64,
    /// `hhea` 的上緣（em；標了 USE_TYPO_METRICS 時是 typo）：Slint 的文字排版把基線放在這個高度（畫面端對齊基線用）。
    pub hhea_ascent: f64,
    /// 可變字型的正規化座標（空的＝預設實例；靜態字型一律空的）
    coords: Vec<F2Dot14>,
    cache: HashMap<char, Option<f64>>,
    /// `kern` 功能用到的 GPOS lookup（第一次量字距時才找）
    kern_lookups: Option<Vec<u16>>,
    kern_cache: HashMap<(char, char), f64>,
}

/// 一個 PairPos 子表裡 (g1, g2) 的第一個字的前進調整（字型單位）；沒有這一對回 None。
fn pair_x(sub: &PairPos<'_>, g1: GlyphId, g2: GlyphId, g2_16: GlyphId16) -> Option<i32> {
    match sub {
        PairPos::Format1(f) => {
            let i = f.coverage().ok()?.get(g1)?;
            let set = f.pair_sets().get(usize::try_from(i).ok()?).ok()?;
            let r = set.find_pair_value_record(g2_16)?;
            Some(i32::from(r.value_record1().x_advance()?))
        }
        PairPos::Format2(f) => {
            f.coverage().ok()?.get(g1)?;
            let c1 = f.class_def1().ok()?.get(g1);
            let c2 = f.class_def2().ok()?.get(g2);
            let [v1, _] = f.value_record_refs(u16::try_from(c1).ok()?, u16::try_from(c2).ok()?)?;
            Some(i32::from(v1.x_advance()?))
        }
        _ => None,
    }
}

impl std::fmt::Debug for Metrics {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Metrics")
            .field("index", &self.index)
            .field("ascent", &self.ascent)
            .field("descent", &self.descent)
            .field("coords", &self.coords)
            .finish_non_exhaustive()
    }
}

impl Metrics {
    /// 從字型檔的位元組建（`index`：TTC 裡第幾個；單一字型是 0）。表格讀不了回 None。
    pub fn new(data: FontData, index: u32) -> Option<Metrics> {
        let font = FontRef::from_index((*data).as_ref(), index).ok()?;
        let upem = f64::from(font.head().ok()?.units_per_em());
        if upem <= 0.0 {
            return None;
        }
        // 上下緣照 Windows 的文字引擎（DirectWrite；Qt 在 Windows 用它）：有 OS/2 表時，標了 USE_TYPO_METRICS 用 typo，
        // 否則用 win 的上下緣；沒有 OS/2 才用 hhea。 和 Qt 比過：Noto Sans JP（hhea 和 win 不同的那一種）、
        // Microsoft JhengHei UI、Yu Gothic UI 的上下緣都一樣
        let hhea = font.hhea().ok()?;
        let (ascent, descent, line_gap) = match font.os2() {
            Ok(os2) => {
                let typo = os2
                    .fs_selection()
                    .contains(read_fonts::tables::os2::SelectionFlags::USE_TYPO_METRICS);
                if typo {
                    (
                        f64::from(os2.s_typo_ascender()),
                        -f64::from(os2.s_typo_descender()),
                        f64::from(os2.s_typo_line_gap()),
                    )
                } else {
                    (
                        f64::from(os2.us_win_ascent()),
                        f64::from(os2.us_win_descent()),
                        0.0,
                    )
                }
            }
            Err(_) => (
                f64::from(hhea.ascender().to_i16()),
                -f64::from(hhea.descender().to_i16()),
                f64::from(hhea.line_gap().to_i16()),
            ),
        };
        let (ascent, descent, line_gap) = (ascent / upem, descent / upem, line_gap / upem);
        let typo = font.os2().ok().filter(|o| {
            o.fs_selection()
                .contains(read_fonts::tables::os2::SelectionFlags::USE_TYPO_METRICS)
        });
        let hhea_ascent = typo.map_or_else(
            || f64::from(hhea.ascender().to_i16()),
            |o| f64::from(o.s_typo_ascender()),
        ) / upem;
        Some(Metrics {
            data,
            index,
            upem,
            ascent,
            descent,
            line_gap,
            hhea_ascent,
            coords: Vec::new(),
            cache: HashMap::new(),
            kern_lookups: None,
            kern_cache: HashMap::new(),
        })
    }

    /// `a` 後面接 `b` 時 `a` 的前進寬要加的調整（em；通常是負的）。字型沒有 GPOS 的 `kern` 或沒有這一對回 0。
    pub fn kern(&mut self, a: char, b: char) -> f64 {
        if let Some(v) = self.kern_cache.get(&(a, b)) {
            return *v;
        }
        let v = (|| -> Option<f64> {
            let font = FontRef::from_index((*self.data).as_ref(), self.index).ok()?;
            let gpos = font.gpos().ok()?;
            if self.kern_lookups.is_none() {
                let list = gpos.feature_list().ok()?;
                let mut v: Vec<u16> = Vec::new();
                for rec in list.feature_records() {
                    if rec.feature_tag() == Tag::new(b"kern")
                        && let Ok(f) = rec.feature(list.offset_data())
                    {
                        for i in f.lookup_list_indices() {
                            if !v.contains(&i.get()) {
                                v.push(i.get());
                            }
                        }
                    }
                }
                self.kern_lookups = Some(v);
            }
            let cmap = font.cmap().ok()?;
            let g1 = cmap.map_codepoint(a)?;
            let g2 = cmap.map_codepoint(b)?;
            let g2_16: GlyphId16 = g2.try_into().ok()?;
            let lookups = gpos.lookup_list().ok()?.lookups();
            let mut total = 0i32;
            for li in self.kern_lookups.as_deref().unwrap_or(&[]) {
                let Ok(lookup) = lookups.get(usize::from(*li)) else {
                    continue;
                };
                let Ok(PositionSubtables::Pair(subs)) = lookup.subtables() else {
                    continue;
                };
                // 同一個 lookup 裡第一個有這一對的子表算數
                for sub in subs.iter().flatten() {
                    if let Some(x) = pair_x(&sub, g1, g2, g2_16) {
                        total += x;
                        break;
                    }
                }
            }
            Some(f64::from(total) / self.upem)
        })()
        .unwrap_or(0.0);
        self.kern_cache.insert((a, b), v);
        v
    }

    /// 照字重（`wght` 軸，例 400、900）量：可變字型換成正規化座標（含 `avar` 的對映）；靜態字型、沒有 `wght` 軸時不變。
    #[must_use]
    pub fn with_weight(mut self, weight: f32) -> Metrics {
        let coords = (|| {
            let font = FontRef::from_index((*self.data).as_ref(), self.index).ok()?;
            let fvar = font.fvar().ok()?;
            let n = fvar.axes().ok()?.len();
            if n == 0 {
                return None;
            }
            let avar = font.avar().ok();
            let mut out = vec![F2Dot14::ZERO; n];
            fvar.user_to_normalized(
                avar.as_ref(),
                [(Tag::new(b"wght"), Fixed::from_f64(f64::from(weight)))],
                &mut out,
            );
            Some(out)
        })()
        .unwrap_or_default();
        if coords != self.coords {
            self.coords = coords;
            self.cache.clear();
        }
        self
    }

    /// 一個字的前進寬（em）；字型裡沒有這個字回 None。
    pub fn advance(&mut self, ch: char) -> Option<f64> {
        if let Some(v) = self.cache.get(&ch) {
            return *v;
        }
        let v = (|| {
            let font = FontRef::from_index((*self.data).as_ref(), self.index).ok()?;
            let gid: GlyphId = font.cmap().ok()?.map_codepoint(ch)?;
            let adv = f64::from(font.hmtx().ok()?.advance(gid)?);
            // 可變字型：加上這個字重的變化量（沒有 HVAR 的可變字型照預設實例量）
            let delta = if self.coords.iter().any(|c| *c != F2Dot14::ZERO) {
                font.hvar()
                    .ok()
                    .and_then(|h| h.advance_delta(gid, &self.coords))
                    .map_or(0.0, |d| d.to_f64())
            } else {
                0.0
            };
            Some((adv + delta) / self.upem)
        })();
        self.cache.insert(ch, v);
        v
    }

    /// 一段字的寬（像素）：各字前進寬的和×字級＋字距×（字數）。字型裡沒有的字照 `fallback_em`（em）算。
    pub fn width(&mut self, text: &str, px: f64, letter_spacing: f64, fallback_em: f64) -> f64 {
        let mut w = 0.0;
        let mut n = 0usize;
        let mut prev: Option<char> = None;
        for ch in text.chars() {
            w += self.advance(ch).unwrap_or(fallback_em) * px;
            if let Some(p) = prev {
                w += self.kern(p, ch) * px;
            }
            prev = Some(ch);
            n += 1;
        }
        w + letter_spacing * n as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 系統裡的一個字型（唯讀；沒有就略過這個測試）。
    fn system_font() -> Option<FontData> {
        for p in [
            "C:/Windows/Fonts/arial.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/System/Library/Fonts/Supplemental/Arial.ttf",
        ] {
            if let Ok(b) = karastella_core::sandbox::read_any(std::path::Path::new(p), 64 << 20) {
                return Some(Arc::new(b));
            }
        }
        None
    }

    #[test]
    fn widths_add_up_and_missing_glyphs_fall_back() {
        let Some(data) = system_font() else {
            return;
        };
        let mut m = Metrics::new(data, 0).expect("讀得了字型");
        assert!(m.ascent > 0.5 && m.ascent < 1.5, "{}", m.ascent);
        assert!(m.descent > 0.0 && m.descent < 0.6, "{}", m.descent);
        let a = m.advance('a').expect("有 a");
        let w = m.width("aa", 48.0, 0.0, 1.0);
        assert!((w - 2.0 * a * 48.0).abs() < 1e-9);
        // 字距每個字加一次
        assert!((m.width("aa", 48.0, 2.0, 1.0) - (w + 4.0)).abs() < 1e-9);
        // 拉丁字型裡沒有假名：照備援寬
        assert_eq!(m.advance('あ'), None);
        assert!((m.width("あ", 48.0, 0.0, 1.0) - 48.0).abs() < 1e-9);
    }

    #[test]
    fn variable_fonts_measure_at_the_requested_weight() {
        // 開發用的明體包（target/fontpack/mincho，cargo xtask 產生；沒有就略過）：拉丁字型是可變字型
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/fontpack/mincho/ShangguSerifTC-VF.otf");
        let Ok(b) = karastella_core::sandbox::read_any(&p, 64 << 20) else {
            return;
        };
        let data: FontData = Arc::new(b);
        let mut base = Metrics::new(data.clone(), 0).expect("讀得了字型");
        let mut heavy = Metrics::new(data.clone(), 0)
            .expect("讀得了字型")
            .with_weight(900.0);
        let mut light = Metrics::new(data, 0)
            .expect("讀得了字型")
            .with_weight(200.0);
        let (b, h, l) = (
            base.width("wonderful", 100.0, 0.0, 1.0),
            heavy.width("wonderful", 100.0, 0.0, 1.0),
            light.width("wonderful", 100.0, 0.0, 1.0),
        );
        assert!(h > b && b >= l, "900 {h}、預設 {b}、200 {l}");
        // 靜態字型照舊（arial 沒有 fvar）
        if let Some(d) = system_font() {
            let mut a = Metrics::new(d.clone(), 0).expect("讀得了字型");
            let mut w = Metrics::new(d, 0).expect("讀得了字型").with_weight(900.0);
            assert_eq!(
                a.width("abc", 48.0, 0.0, 1.0),
                w.width("abc", 48.0, 0.0, 1.0)
            );
        }
    }

    #[test]
    fn the_font_is_shared_not_copied() {
        let Some(data) = system_font() else {
            return;
        };
        let m = Metrics::new(data.clone(), 0).expect("讀得了字型");
        let heavy = m.clone().with_weight(900.0);
        // 三個拿的是同一份
        assert_eq!(Arc::strong_count(&data), 3);
        drop((m, heavy));
        assert_eq!(Arc::strong_count(&data), 1);
    }

    #[test]
    fn garbage_is_not_a_font() {
        assert!(Metrics::new(Arc::new(vec![0u8; 64]), 0).is_none());
    }
}
