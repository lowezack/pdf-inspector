//! Overprinted text: one run painted again on top of itself.
//!
//! Producers fake bold, outline or a drop shadow by painting the same text
//! twice or more, each copy shifted by a fraction of a point (WPS and other
//! Chinese converters draw a bold heading twice 0.3 pt apart; pdflatex
//! highlight macros paint a term eleven times, 0.11 pt further right each
//! time; a drop shadow sits about 1.4 pt off at 33 pt). The reader sees one
//! copy, but every copy becomes a text item and the line merge interleaves
//! them glyph by glyph: "标题文字" comes out "标标题题文文字字".
//!
//! A run is an overprint when an earlier run on the page has the same text,
//! font size, rotation and marked-content id and lies within a tenth of an
//! em of it on both axes. A copy can lie that close to its original only by
//! overlapping it, so distinct content never qualifies; a word repeated on
//! the same line is at least a word's width away. A dropped copy's position
//! counts as seen as well, so a smear of copies that drifts further with
//! each paint collapses to its first copy.

use std::collections::HashMap;

use super::clip_boundaries::ClipRect;
use crate::types::{ItemType, TextItem};

/// Largest offset, in em of the run's font size, at which a repeated run
/// still counts as painted over its original.
const OVERPRINT_EM: f32 = 0.1;
/// Font sizes differing by less than this (points) are the same size.
const FONT_SIZE_TOLERANCE: f32 = 0.1;
/// Bound on the positions remembered per identity, so a pathological page
/// with thousands of identical runs stays linear.
const MAX_POSITIONS_PER_IDENTITY: usize = 64;

#[derive(Hash, PartialEq, Eq)]
struct RunIdentity<'a> {
    text: &'a str,
    page: u32,
    mcid: Option<i64>,
    /// Rotation in tenths of a degree.
    rotation: i32,
}

#[derive(Clone, Copy)]
struct Paint {
    x: f32,
    y: f32,
    font_size: f32,
}

impl Paint {
    fn covers(self, other: Paint) -> bool {
        let reach = OVERPRINT_EM * self.font_size.max(other.font_size);
        (self.font_size - other.font_size).abs() < FONT_SIZE_TOLERANCE
            && (self.x - other.x).abs() <= reach
            && (self.y - other.y).abs() <= reach
    }
}

fn identity(item: &TextItem) -> Option<(RunIdentity<'_>, Paint)> {
    if !matches!(item.item_type, ItemType::Text) {
        return None;
    }
    let text = item.text.trim();
    if text.is_empty()
        || !item.x.is_finite()
        || !item.y.is_finite()
        || !item.rotation.is_finite()
        || !item.font_size.is_finite()
        || item.font_size <= 0.0
    {
        return None;
    }
    Some((
        RunIdentity {
            text,
            page: item.page,
            mcid: item.mcid,
            rotation: (item.rotation * 10.0).round() as i32,
        },
        Paint {
            x: item.x,
            y: item.y,
            font_size: item.font_size,
        },
    ))
}

/// Drops runs painted over an earlier copy of themselves, keeping the first
/// copy in stream order. `clips` and `replaced_text` run parallel to `items`
/// and lose the same entries. Returns how many runs were dropped.
pub(super) fn drop_overprinted_runs(
    items: &mut Vec<TextItem>,
    clips: &mut Vec<Option<ClipRect>>,
    replaced_text: &mut Vec<bool>,
) -> usize {
    debug_assert_eq!(items.len(), clips.len());
    debug_assert_eq!(items.len(), replaced_text.len());
    let mut seen: HashMap<RunIdentity<'_>, Vec<Paint>> = HashMap::new();
    let keep: Vec<bool> = items
        .iter()
        .map(|item| {
            let Some((identity, paint)) = identity(item) else {
                return true;
            };
            let positions = seen.entry(identity).or_default();
            let overprint = positions.iter().any(|seen| seen.covers(paint));
            if positions.len() < MAX_POSITIONS_PER_IDENTITY {
                positions.push(paint);
            }
            !overprint
        })
        .collect();
    drop(seen);
    let dropped = keep.iter().filter(|keep| !**keep).count();
    if dropped == 0 {
        return 0;
    }
    let mut index = 0;
    items.retain(|_| {
        index += 1;
        keep[index - 1]
    });
    retain_by(clips, &keep);
    retain_by(replaced_text, &keep);
    dropped
}

/// Removes the entries `keep` marks false from a list parallel to the items.
fn retain_by<T>(list: &mut Vec<T>, keep: &[bool]) {
    let mut index = 0;
    list.retain(|_| {
        index += 1;
        keep.get(index - 1).copied().unwrap_or(true)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str, x: f32, y: f32) -> TextItem {
        TextItem {
            text: text.into(),
            x,
            y,
            width: 12.0 * text.chars().count() as f32,
            height: 12.0,
            font: "F1".into(),
            font_tag: String::new(),
            legacy_symbol_rewrite: false,
            font_size: 12.0,
            page: 1,
            is_bold: false,
            is_italic: false,
            font_weight: None,
            bold_source: None,
            fixed_pitch: None,
            fill_color: None,
            stroke_color: None,
            render_mode: None,
            is_underline: false,
            is_strikeout: false,
            layout_strikeout: false,
            rotation: 0.0,
            advance_known: true,
            item_type: ItemType::Text,
            mcid: None,
            baseline_shift: 0.0,
        }
    }

    fn texts_after(mut items: Vec<TextItem>) -> Vec<String> {
        let mut clips = vec![None; items.len()];
        let mut replaced = vec![false; items.len()];
        drop_overprinted_runs(&mut items, &mut clips, &mut replaced);
        assert_eq!(clips.len(), items.len());
        assert_eq!(replaced.len(), items.len());
        items.into_iter().map(|item| item.text).collect()
    }

    // WPS-style fake bold: a heading painted twice, the second copy 0.3 pt
    // to the left.
    #[test]
    fn fake_bold_copy_shifted_a_fraction_of_a_point_is_dropped() {
        let texts = texts_after(vec![
            run("第一章 概述", 80.0, 580.0),
            run("第一章 概述", 79.7, 580.0),
            run("1、本章介绍", 80.0, 560.0),
        ]);
        assert_eq!(texts, ["第一章 概述", "1、本章介绍"]);
    }

    // pdflatex highlight: eleven copies, each 0.11 pt further right than the
    // last, so the final copy is 1.1 pt (beyond a tenth of an em) from the
    // first.
    #[test]
    fn drifting_smear_of_copies_collapses_to_the_first() {
        let items = (0..11)
            .map(|copy| run("tensor", 100.0 + 0.11 * copy as f32, 700.0))
            .collect();
        assert_eq!(texts_after(items), ["tensor"]);
    }

    // Per-glyph drop shadow: grey copy first, dark copy 1.4 pt up and left at
    // 33 pt.
    #[test]
    fn per_glyph_drop_shadow_keeps_one_copy_of_each_glyph() {
        let mut items = Vec::new();
        for (index, glyph) in ["D", "e", "f"].into_iter().enumerate() {
            let x = 126.6 + 20.0 * index as f32;
            let mut shadow = run(glyph, x, 670.5);
            shadow.font_size = 33.0;
            let mut face = run(glyph, x - 1.4, 671.9);
            face.font_size = 33.0;
            items.push(shadow);
            items.push(face);
        }
        assert_eq!(texts_after(items), ["D", "e", "f"]);
    }

    #[test]
    fn repeated_words_and_glyphs_that_do_not_overlap_are_kept() {
        let texts = texts_after(vec![
            // "谢谢" drawn glyph by glyph, a full em apart.
            run("谢", 100.0, 700.0),
            run("谢", 112.0, 700.0),
            // The same value in two table cells.
            run("0.5", 200.0, 700.0),
            run("0.5", 260.0, 700.0),
            // The same text on the next line.
            run("合格", 100.0, 686.0),
            run("合格", 100.0, 672.0),
            // Same position, different size: not a copy.
            run("A", 300.0, 700.0),
            {
                let mut big = run("A", 300.0, 700.0);
                big.font_size = 18.0;
                big
            },
        ]);
        assert_eq!(texts.len(), 8);
    }

    #[test]
    fn different_text_painted_at_the_same_spot_is_kept() {
        let texts = texts_after(vec![run("正常", 100.0, 700.0), run("异常", 100.2, 700.0)]);
        assert_eq!(texts, ["正常", "异常"]);
    }

    #[test]
    fn parallel_lists_lose_the_dropped_entries() {
        let mut items = vec![
            run("标题", 10.0, 700.0),
            run("标题", 10.3, 700.0),
            run("正文", 10.0, 680.0),
        ];
        let mut clips = vec![None; 3];
        let mut replaced = vec![false, true, false];
        assert_eq!(
            drop_overprinted_runs(&mut items, &mut clips, &mut replaced),
            1
        );
        assert_eq!(replaced, [false, false]);
    }
}
