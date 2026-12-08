//! Every colour comes from three: the page, the ink, and one accent that means "you are here".

use rune::{Color, Spring, SpringPair, TextStyle, oklch};

pub struct Theme {
    pub dark: bool,
    pub page: Color,
    pub side: Color,
    /// A block of writing.
    pub block: Color,
    /// Things that float: the palette, the toast.
    pub raised: Color,
    pub ink: Color,
    pub muted: Color,
    pub line: Color,
    /// The lines from a block to what it led to.
    pub wire: Color,
    pub hover: Color,
    pub on: Color,
    pub accent: Color,
    pub selection: Color,
}

impl Theme {
    pub fn new(dark: bool) -> Theme {
        let (from, to) = if dark { (0.145, 0.95) } else { (1.0, 0.21) };
        let accent = if dark { oklch(0.79, 0.11, 45.0) } else { oklch(0.6, 0.16, 42.0) };
        // Steps from page to ink, even to the eye. They're solid, so lines that cross don't darken.
        let step = |t: f32| oklch(from + (to - from) * t, 0.0, 0.0);
        let (page, ink) = (step(0.0), step(1.0));
        Theme {
            dark,
            page,
            side: if dark { step(-0.025) } else { step(0.025) },
            block: step(if dark { 0.075 } else { 0.045 }),
            raised: if dark { step(0.095) } else { page },
            ink,
            muted: step(if dark { 0.62 } else { 0.6 }),
            line: step(if dark { 0.15 } else { 0.12 }),
            wire: step(if dark { 0.36 } else { 0.28 }),
            hover: ink.alpha(0.06),
            on: ink.alpha(0.09),
            accent,
            selection: accent.alpha(if dark { 0.32 } else { 0.24 }),
        }
    }
}

pub const LINE: f32 = 26.0;
/// Everything you write is this one size, wherever it is.
pub const TEXT: TextStyle = TextStyle::new(16.0, 400.0).lh(LINE);
pub const TITLE: TextStyle = TextStyle::new(14.0, 550.0).lh(20.0);
pub const LABEL: TextStyle = TextStyle::new(13.0, 450.0).lh(20.0);
pub const SMALL: TextStyle = TextStyle::new(12.0, 450.0).lh(16.0);

/// How things move. Nothing bounces: the page is for reading.
///
/// Everything that shares an edge shares a spring, so no gap opens between them on the way.
pub const MOVE: Spring = Spring::new(0.28, 0.0);
pub const MOVES: SpringPair = SpringPair::new(MOVE, MOVE);
/// Things that arrive in place, and go quicker than they came.
pub const FADE: SpringPair = SpringPair::new(Spring::new(0.2, 0.0), Spring::new(0.13, 0.0));
