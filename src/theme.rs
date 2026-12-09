//! Black, white and the greys between. The brightest line on the page is where you are.

use rune::{Color, Family, Spring, SpringPair, TextStyle};

pub struct Theme {
    pub dark: bool,
    pub page: Color,
    pub side: Color,
    /// A block of writing.
    pub block: Color,
    /// Things that float: the palette, the toast.
    pub raised: Color,
    pub ink: Color,
    /// Names in a list, beside the one that's open.
    pub soft: Color,
    pub muted: Color,
    pub line: Color,
    /// The lines from a block to what it led to.
    pub wire: Color,
    /// Around what the block you're in came from, and what it led to.
    pub near: Color,
    /// The dots behind the name of the day.
    pub speck: Color,
    pub hover: Color,
    pub on: Color,
    pub selection: Color,
    /// Behind what's highlighted, with its ink on top.
    pub highlight: Color,
}

impl Theme {
    pub fn new(dark: bool) -> Theme {
        // The same colours as ryanlatimer.dev.
        let grey = |d: u8, l: u8| {
            let v = if dark { d } else { l };
            rune::color::hex(&format!("#{v:02x}{v:02x}{v:02x}")).expect("a colour")
        };
        let (page, ink) = (grey(0x00, 0xff), grey(0xed, 0x0a));
        Theme {
            dark,
            page,
            side: page,
            block: page,
            raised: grey(0x0a, 0xff),
            ink,
            soft: grey(0xc4, 0x3a),
            muted: grey(0x8f, 0x73),
            line: grey(0x26, 0xe5),
            wire: grey(0x52, 0xb0),
            near: grey(0x76, 0x8a),
            speck: grey(0x3a, 0xc4),
            hover: ink.alpha(0.06),
            on: ink.alpha(0.1),
            selection: ink.alpha(if dark { 0.28 } else { 0.18 }),
            highlight: rune::color::hex(if dark { "#facc15" } else { "#fde047" }).expect("a colour").alpha(if dark { 0.8 } else { 0.9 }),
        }
    }
}

/// The entry reads like a page of a book, and thoughts like notes in its margin.
pub const TEXT: TextStyle = TextStyle::new(17.0, 400.0).lh(28.0);
pub const NOTE_LINE: f32 = 24.0;
pub const NOTE: TextStyle = TextStyle::new(15.0, 400.0).lh(NOTE_LINE);
const PIXEL: Family = Family::Named("Geist Pixel");
/// The name of the day, over the page and then in the bar.
pub const DAY: TextStyle = TextStyle::new(52.0, 400.0).family(PIXEL).lh(56.0);
/// A note's title, which can be a whole sentence.
pub const HEADING_LINE: f32 = 46.0;
pub const HEADING: TextStyle = TextStyle::new(40.0, 400.0).family(PIXEL).lh(HEADING_LINE);
pub const NAME: TextStyle = TextStyle::new(16.0, 400.0).family(PIXEL).lh(20.0);
/// The numbers in the statistics.
pub const FIGURE: TextStyle = TextStyle::new(28.0, 400.0).family(PIXEL).lh(32.0);
/// Capitals over a group of things.
pub const HEAD: TextStyle = TextStyle::new(12.0, 400.0).family(PIXEL).lh(16.0).tracking(0.9);
/// The sidebar: a group's name, a page's, the one that's open, and the date beside it.
pub const GROUP: TextStyle = TextStyle::new(12.0, 500.0).lh(16.0);
pub const ROW: TextStyle = TextStyle::new(14.0, 420.0).lh(20.0);
pub const HERE: TextStyle = TextStyle::new(14.0, 520.0).lh(20.0);
pub const DATE: TextStyle = TextStyle::new(12.0, 450.0).lh(20.0);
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
