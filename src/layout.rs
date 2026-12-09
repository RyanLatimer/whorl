//! Where the blocks go, as plain arithmetic. An entry that hasn't branched is one centred column.
//! Once it has, it moves left, and whatever a block led to sits in the next column, starting level
//! with it.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

use crate::theme::NOTE_LINE;
use crate::tree::{Id, Tree};

/// A hasher for block ids: small integers from our own tree, never attacker-controlled keys, so
/// a fast multiplicative mix (finished with a splitmix64 avalanche) is enough — the default
/// SipHash spends most of its time on keys that are already well spread.
#[derive(Default)]
pub struct IdHasher(u64);

impl Hasher for IdHasher {
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        }
    }

    #[inline]
    fn write_u32(&mut self, i: u32) {
        self.0 = (self.0 ^ u64::from(i)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }

    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.0 = (self.0 ^ i).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }

    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.write_u64(i as u64);
    }

    #[inline]
    fn finish(&self) -> u64 {
        let mut z = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

/// A map by block id, with [`IdHasher`].
pub type IdMap<V> = HashMap<Id, V, BuildHasherDefault<IdHasher>>;

/// Between a block and the column to its right, where the lines run.
pub const GAP_X: f32 = 48.0;
/// From a block's right edge to the line its thoughts hang from.
pub const RAIL: f32 = 24.0;
/// Above and below the words of a paragraph, and of a thought.
pub const ENTRY_PAD: f32 = 5.0;
pub const THOUGHT_PAD: f32 = 7.0;
/// Either side of the words of any block, whether or not there's a box round it.
pub const SIDE: f32 = 14.0;
/// From the top of any block to the middle of its first line, so first lines sit level.
pub const MID: f32 = 19.0;
const ENTRY_GAP: f32 = 6.0;
/// Beside a paragraph that has branched, which has a box round it.
const BOX_GAP: f32 = 14.0;
const THOUGHT_GAP: f32 = 8.0;
/// Between the last thought of one paragraph and the first of the next.
const GROUP_GAP: f32 = 20.0;
const HEADING_GAP: f32 = 14.0;
/// A folded thought shows this much before it's cut off: three lines.
pub const REST: f32 = 2.0 * THOUGHT_PAD + 3.0 * NOTE_LINE;

/// As wide as writing gets. Any wider is hard to read.
const ENTRY_MAX: f32 = 720.0 + 2.0 * SIDE;
const THOUGHT_MIN: f32 = 240.0;
const THOUGHT_MAX: f32 = 360.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Widths {
    pub entry: f32,
    pub thought: f32,
}

impl Widths {
    /// For `columns` on a page `view` wide: all of it, then two thirds and a third, then a half
    /// and two quarters. Columns after that keep the same widths, and the page slides along.
    pub fn of(view: f32, columns: usize) -> Widths {
        let fit = view - 2.0 * edge(view);
        let (three, two) = (fit - 2.0 * GAP_X, fit - GAP_X);
        let split = |room: f32, thoughts: f32, share: f32| {
            let thought = (room * share).floor().clamp(THOUGHT_MIN, THOUGHT_MAX);
            Widths { entry: (room - thoughts * thought).min(ENTRY_MAX), thought }
        };
        if columns <= 1 {
            Widths { entry: fit.min(ENTRY_MAX), thought: THOUGHT_MIN }
        } else if columns > 2 && three >= 900.0 {
            split(three, 2.0, 0.25)
        } else if two >= 600.0 {
            split(two, 1.0, 1.0 / 3.0)
        } else {
            // The edge of the next column still shows that there's more.
            let w = (fit - 32.0).min(400.0);
            Widths { entry: w, thought: w.min(320.0) }
        }
    }
}

/// The least space there is around the page's content.
pub fn edge(view: f32) -> f32 {
    if view < 560.0 { 16.0 } else { 32.0 }
}

/// Where the entry starts, so that everything is centred if it fits.
pub fn left(view: f32, columns: usize) -> f32 {
    let w = Widths::of(view, columns);
    let wide = w.entry + columns.saturating_sub(1) as f32 * (GAP_X + w.thought);
    ((view - wide) / 2.0).floor().max(edge(view))
}

/// How far along a page `view` wide, showing from `x`, has to slide for a block `depth` deep to
/// show, with the column after it if it `led` to something. Not so far that the block itself
/// starts to leave.
pub fn along(view: f32, columns: usize, x: f32, depth: usize, led: bool) -> Option<f32> {
    let w = Widths::of(view, columns);
    let start = left(view, columns) + if depth == 0 { 0.0 } else { w.entry + GAP_X + (depth - 1) as f32 * (w.thought + GAP_X) };
    let end = start + if depth == 0 { w.entry } else { w.thought } + if led { GAP_X + w.thought } else { 0.0 } + edge(view);
    let most = if depth == 0 { 0.0 } else { start - edge(view) };
    // The page only goes as far as its last column.
    let last = left(view, columns) + w.entry + columns.saturating_sub(1) as f32 * (GAP_X + w.thought) + edge(view) - view;
    let to = x.max(end - view).min(most).min(last).max(0.0);
    ((to - x).abs() > 1.0).then_some(to)
}

/// Whether a block `depth` deep only shows once its entry has slid off the side.
pub fn far(view: f32, columns: usize, depth: usize) -> bool {
    let w = Widths::of(view, columns);
    depth > 0 && left(view, columns) + w.entry + depth as f32 * (GAP_X + w.thought) > view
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
    pub fn mid(&self) -> f32 {
        self.y + MID
    }
}

/// How tall each thought is while it's folded, given how tall it is in full. Nothing is cut off
/// that there's room for: space beside a long paragraph, or beside a thought that led to a lot,
/// goes to the thoughts that could use it. It doesn't depend on which thought is open, so opening
/// one never changes another.
pub fn rest(t: &Tree, full: &dyn Fn(Id) -> f32) -> IdMap<f32> {
    let mut need = IdMap::default();
    let mut out = IdMap::default();
    for (n, &p) in t.paragraphs().iter().enumerate() {
        least(t, p, full, &mut need);
        // Down to where the next paragraph would start anyway, less the space between groups.
        let kids = t[p].kids.iter().map(|k| need[k] + THOUGHT_GAP).sum::<f32>() - THOUGHT_GAP;
        share(t, p, kids.max(full(p) + gap(t, n) - GROUP_GAP), full, &need, &mut out);
    }
    out
}

/// The space after paragraph `n`.
fn gap(t: &Tree, n: usize) -> f32 {
    let boxed = t.paragraphs()[n..].iter().take(2).any(|&p| !t[p].kids.is_empty());
    if boxed { BOX_GAP } else { ENTRY_GAP }
}

/// The height `id` takes with everything under it, when thoughts show no more than `REST`.
fn least(t: &Tree, id: Id, full: &dyn Fn(Id) -> f32, need: &mut IdMap<f32>) -> f32 {
    let own = if t.is_paragraph(id) { full(id) } else { full(id).min(REST) };
    let kids: f32 = t[id].kids.iter().map(|&k| least(t, k, full, need) + THOUGHT_GAP).sum();
    let all = own.max(kids - THOUGHT_GAP);
    need.insert(id, all);
    all
}

/// Fits `id` and everything under it into `room`, and gives the height they took.
fn share(t: &Tree, id: Id, room: f32, full: &dyn Fn(Id) -> f32, need: &IdMap<f32>, out: &mut IdMap<f32>) -> f32 {
    let whole = full(id);
    // Cut between lines, never through one.
    let own = if t.is_paragraph(id) || whole <= room { whole } else { REST + ((room - REST) / NOTE_LINE).floor().max(0.0) * NOTE_LINE };
    out.insert(id, own);
    let mut spare = room - t[id].kids.iter().map(|k| need[k] + THOUGHT_GAP).sum::<f32>() + THOUGHT_GAP;
    let mut kids = 0.0;
    for &k in &t[id].kids {
        let took = share(t, k, need[&k] + spare, full, need, out);
        spare -= took - need[&k];
        kids += took + THOUGHT_GAP;
    }
    own.max(kids - THOUGHT_GAP)
}

/// Every block's place, and how wide and tall they are together.
pub fn lay(t: &Tree, w: Widths, height: &dyn Fn(Id) -> f32) -> (IdMap<Place>, [f32; 2]) {
    let mut out = IdMap::default();
    let (mut y, mut tall) = (0.0f32, 0.0f32);
    for (n, &p) in t.paragraphs().iter().enumerate() {
        if y > 0.0 && t.is_heading(p) {
            y += HEADING_GAP;
        }
        let kids = column(t, p, 0.0, y, w, height, &mut out);
        let own = out[&p].h;
        tall = y + own.max(kids);
        // An entry with short notes beside it keeps the spacing of plain writing.
        y += (own + gap(t, n)).max(if kids > 0.0 { kids + GROUP_GAP } else { 0.0 });
    }
    let wide = out.values().map(|p| p.x + p.w).fold(0.0, f32::max);
    (out, [wide, tall])
}

/// Places `id` at `(x, y)` with everything under it, and gives the height of what's under it.
fn column(t: &Tree, id: Id, x: f32, y: f32, w: Widths, height: &dyn Fn(Id) -> f32, out: &mut IdMap<Place>) -> f32 {
    let (bw, h) = (if t.is_paragraph(id) { w.entry } else { w.thought }, height(id));
    let (mut at, mut last) = (0.0, 0.0);
    for &k in &t[id].kids {
        last = at;
        let under = column(t, k, x + bw + GAP_X, y + at, w, height, out);
        at += out[&k].h.max(under) + THOUGHT_GAP;
    }
    let kids = (at - THOUGHT_GAP).max(0.0);
    // Never past the last thought, where the line it hangs from ends.
    out.insert(id, Place { x, y, w: bw, h, slide: last.min(h.max(kids) - h).max(0.0) });
    kids
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_never_overlap_and_lines_run_level() {
        let t = Tree::parse("One\n\n- a\n  - b\n  - c\n- d\n\nTwo\n\n- e\n\n# Three\n");
        let w = Widths::of(1400.0, 3);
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
                    assert_eq!(pa.mid(), p[k].mid());
                }
            }
        }
    }

    #[test]
    fn thoughts_fold_only_as_far_as_they_need_to() {
        let t = Tree::parse("One\n\n- a\n  - b\n  - c\n- d\n\nTwo\n\n- e\n");
        let w = Widths::of(1400.0, 3);
        for seed in 0..200u32 {
            let full = |id: Id| 2.0 * THOUGHT_PAD + (1 + id * 37 * (seed + 1) % 13) as f32 * NOTE_LINE;
            let least = |id: Id| if t.is_paragraph(id) { full(id) } else { full(id).min(REST) };
            let folded = rest(&t, &full);
            // Using the room there is never makes the page longer.
            let tall = lay(&t, w, &|id| folded[&id]).1[1];
            assert_eq!(tall, lay(&t, w, &least).1[1], "{seed}");
            for id in t.order() {
                assert!(folded[&id] >= least(id) && folded[&id] <= full(id), "{seed} {id}");
            }
        }
        // Beside a long paragraph there's room for all of it.
        let folded = rest(&t, &|id| if t.is_paragraph(id) { 500.0 } else { 400.0 });
        assert_eq!(folded[&t.order()[6]], 400.0);
    }

    #[test]
    fn the_entry_gives_way_to_thoughts() {
        let w = |columns| Widths::of(1100.0, columns);
        assert_eq!((w(1).entry, left(1100.0, 1)), (748.0, 176.0));
        assert_eq!(w(2), Widths { entry: 659.0, thought: 329.0 });
        assert_eq!(w(3), Widths { entry: 460.0, thought: 240.0 });
        assert_eq!(w(6), w(3));
    }

    #[test]
    fn a_narrow_window_still_shows_there_is_more() {
        for view in 340..2600 {
            let view = view as f32;
            for columns in 1..6 {
                let w = Widths::of(view, columns);
                let x = left(view, columns);
                assert!(w.entry >= 260.0 && w.thought >= 240.0 && x + w.entry <= view, "{view}");
                assert!(columns == 1 || x + w.entry + GAP_X <= view + 1.0, "{view}");
                // Wide enough for three columns, opening a thought never slides the entry away.
                if view >= 1060.0 {
                    assert_eq!(along(view, columns, 0.0, 1, true).filter(|_| columns > 2), None, "{view}");
                }
            }
        }
    }
}
