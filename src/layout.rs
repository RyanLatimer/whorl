//! Where the blocks go, as plain arithmetic: the entry runs down the left, and whatever a block
//! led to sits in the next column, starting level with it.

use std::collections::HashMap;

use crate::tree::{Id, ROOT, Tree};

/// Between a block and the column to its right, where the lines run.
pub const GAP_X: f32 = 48.0;
/// From a block's right edge to the line its thoughts hang from.
pub const RAIL: f32 = 24.0;
/// From the top of a block to the middle of its first line.
pub const ENTRY_MID: f32 = 24.0;
pub const THOUGHT_MID: f32 = 20.0;
const ENTRY_GAP: f32 = 10.0;
const THOUGHT_GAP: f32 = 8.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Widths {
    pub entry: f32,
    pub thought: f32,
}

impl Widths {
    /// For a page `view` wide. The entry, a thought and what it led to fit whole if they can, then
    /// the entry and a thought. Nothing depends on what's written, so text never re-wraps while
    /// you work.
    pub fn of(view: f32) -> Widths {
        let fit = view - 2.0 * edge(view);
        let (three, two) = (fit - 2.0 * GAP_X, fit - GAP_X);
        if three >= 900.0 {
            Widths { entry: (three * 0.41).floor().min(480.0), thought: (three * 0.295).floor().min(340.0) }
        } else if two >= 600.0 {
            Widths { entry: (two * 0.56).floor().min(440.0), thought: (two * 0.44).floor().min(320.0) }
        } else {
            // The edge of the next column still shows that there's more.
            let w = (fit - 32.0).min(400.0);
            Widths { entry: w, thought: w.min(320.0) }
        }
    }
}

/// Space around the page's content.
pub fn edge(view: f32) -> f32 {
    if view < 560.0 { 16.0 } else { 32.0 }
}

/// How far along a page `view` wide, showing from `x`, has to slide for a block `depth` deep to
/// show with the column after it. Not so far that the block itself starts to leave.
pub fn along(view: f32, x: f32, depth: usize) -> Option<f32> {
    let w = Widths::of(view);
    let left = if depth == 0 { 0.0 } else { w.entry + GAP_X + (depth - 1) as f32 * (w.thought + GAP_X) } + edge(view);
    let right = left + if depth == 0 { w.entry } else { w.thought } + GAP_X + w.thought + edge(view);
    let to = (right - view).min(left - edge(view)).max(0.0);
    (to > x + 1.0).then_some(to)
}

/// Whether a block `depth` deep only shows once its entry has slid off the side.
pub fn far(view: f32, depth: usize) -> bool {
    let w = Widths::of(view);
    depth > 0 && edge(view) + w.entry + depth as f32 * (GAP_X + w.thought) > view
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// How far a block may slide down to stay beside what it led to.
    pub slide: f32,
}

impl Place {
    pub fn mid(&self, paragraph: bool) -> f32 {
        self.y + if paragraph { ENTRY_MID } else { THOUGHT_MID }
    }
}

/// Every block's place, and how wide and tall they are together.
pub fn lay(t: &Tree, w: Widths, height: &dyn Fn(Id) -> f32) -> (HashMap<Id, Place>, [f32; 2]) {
    let mut out = HashMap::new();
    let mut y = 0.0;
    for &p in t.paragraphs() {
        y += column(t, p, 0.0, y, w, height, &mut out) + ENTRY_GAP;
    }
    let wide = out.values().map(|p| p.x + p.w).fold(0.0, f32::max);
    (out, [wide, (y - ENTRY_GAP).max(0.0)])
}

/// Places `id` at `(x, y)` with everything under it, and gives the height they take.
fn column(t: &Tree, id: Id, x: f32, y: f32, w: Widths, height: &dyn Fn(Id) -> f32, out: &mut HashMap<Id, Place>) -> f32 {
    let paragraph = t[id].parent == ROOT;
    let (bw, h) = (if paragraph { w.entry } else { w.thought }, height(id));
    // First lines sit level, so the line between a block and its first thought runs straight.
    let top = if paragraph { ENTRY_MID - THOUGHT_MID } else { 0.0 };
    let (mut at, mut last) = (top, top);
    for &k in &t[id].kids {
        last = at;
        at += column(t, k, x + bw + GAP_X, y + at, w, height, out) + THOUGHT_GAP;
    }
    let kids = if t[id].kids.is_empty() { 0.0 } else { at - THOUGHT_GAP };
    let all = h.max(kids);
    // Never past the last thought, where the line it hangs from ends.
    out.insert(id, Place { x, y, w: bw, h, slide: (last - top).min(all - h).max(0.0) });
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_never_overlap_and_lines_run_level() {
        let t = Tree::parse("One\n\n- a\n  - b\n  - c\n- d\n\nTwo\n\n- e\n\nThree\n");
        let w = Widths::of(1400.0);
        // Uneven heights, so that sometimes the parent is taller and sometimes its thoughts are.
        for seed in 0..40u32 {
            let (p, [wide, tall]) = lay(&t, w, &|id| 40.0 + (id * 37 * (seed + 1) % 11) as f32 * 26.0);
            let all: Vec<_> = t.order();
            for (n, a) in all.iter().enumerate() {
                let pa = p[a];
                assert!(pa.x + pa.w <= wide && pa.y + pa.h + pa.slide <= tall);
                for b in &all[n + 1..] {
                    let pb = p[b];
                    assert!(pa.x + pa.w < pb.x || pb.x + pb.w < pa.x || pa.y + pa.h + pa.slide <= pb.y || pb.y + pb.h + pb.slide <= pa.y, "{a} {b}");
                }
                if let Some(k) = t[*a].kids.first() {
                    assert_eq!(pa.mid(t.is_paragraph(*a)), p[k].mid(false));
                }
            }
        }
    }

    #[test]
    fn a_narrow_window_still_shows_there_is_more() {
        for view in 340..2000 {
            let w = Widths::of(view as f32);
            assert!(w.entry >= 260.0 && w.thought >= 250.0 && edge(view as f32) + w.entry + GAP_X <= view as f32 + 1.0, "{view}");
            // Wide enough for three columns, opening a thought never slides the entry away.
            if view >= 1060 {
                assert_eq!(along(view as f32, 0.0, 1), None, "{view}");
            }
        }
    }
}
