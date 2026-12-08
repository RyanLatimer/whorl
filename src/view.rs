//! What the window shows: a bar, the list of notes and days, and the page.

use jiff::civil::Date;
use rune::{
    Block, CaretStyle, Color, Cursor, Cx, Edge, El, HelpLook, Icon, RichStyle, ScrollSpec, Spring, Transition, Tx, col, edit_access, el, icon, row, text, text_input,
};

use crate::app::{Act, App, Command, Go, Page, TITLE, block_key, field_key};
use crate::{icons, journal};
use crate::layout::{self, ENTRY_PAD, GAP_X, MID, RAIL, THOUGHT_PAD, Widths};
use crate::theme::{self, Theme};
use crate::tree::{Id, ROOT};

pub const FONTS: &[&[u8]] = &[
    include_bytes!("../assets/fonts/Geist.ttf"),
    include_bytes!("../assets/fonts/GeistMono.ttf"),
    include_bytes!("../assets/fonts/Geist-Italic.ttf"),
    include_bytes!("../assets/fonts/GeistPixel-Circle.ttf"),
];

const BAR_H: f32 = 48.0;
const SIDE_W: f32 = 248.0;
/// Below this the sidebar would leave too little room to write beside it.
const SIDE_MIN: f32 = 900.0;
/// The name of the page goes here, over a field of dots, and scrolls away with it.
const TOP: f32 = 152.0;
const FIELD: f32 = 154.0;
/// Where the pointer is when it's nowhere near the dots.
pub const AWAY: [f32; 2] = [-999.0, -999.0];
/// How far the page scrolls before the bar takes over the name.
const GONE: f32 = 72.0;
/// How far from the top a block holds while what it led to scrolls past.
const HOLD: f32 = 16.0;
const WIRE: f32 = 1.0;
/// Kept clear for the scroll bars, so they never lie over the writing.
const GUTTER: f32 = 12.0;
/// How long scroll bars stay after the page stops.
const LINGER: std::time::Duration = std::time::Duration::from_millis(900);
const MOD: &str = if cfg!(target_os = "macos") { "⌘" } else { "Ctrl " };

pub fn view(s: &App, cx: &mut Cx<App>) -> El {
    cx.zoom(s.zoom);
    let t = Theme::new(s.dark.unwrap_or(cx.system_dark()));
    s.drawn_dark.set(t.dark);
    cx.foreground(t.ink);
    cx.focus_ring(2.0, 2.0, t.ink);
    cx.help_look(HelpLook::system(t.dark).fill(t.raised).ink(t.ink).ring(1.0, t.line).radius(6.0).font(theme::SMALL));
    let (w, h) = cx.window_size();
    let side = s.sidebar && w >= SIDE_MIN;

    let mut body = row().key("body").w_full().grow(1.0).min_h(0.0).motion(theme::MOVE);
    if side {
        body = body.child(sidebar(s, &t, h - BAR_H));
    }
    body = body.child(page(s, cx, &t, if side { w - SIDE_W } else { w } - GUTTER, h - BAR_H));
    let mut root = col().key("root").w_full().h_full().fill(t.page).child(bar(s, cx, &t, w)).child(body);
    if let Some(toast) = toast(s, &t, w) {
        root = root.child(toast);
    }
    if s.palette.is_some() || s.keys {
        root = root.child(shade());
    }
    if s.palette.is_some() {
        root = root.child(palette(s, &t, w, h));
    }
    if s.keys {
        root = root.child(keys(&t, w, h));
    }
    let bars = s.bars.clone();
    let left = if side { SIDE_W } else { 0.0 };
    root.on_pointer_move_local(move |s: &mut App, at, tx| {
        bars.pulse(1.0, 0.0, LINGER);
        // The dots near it light up.
        let y = at.y - BAR_H + s.scroll.get();
        s.pointer.set(if y < FIELD + 110.0 && !s.still.get() { [at.x - left, y] } else { AWAY });
        if std::mem::replace(&mut s.hands, true) {
            tx.live_only();
        }
    })
    .on_drop_files(|s: &mut App, files, tx| {
        if let Some(path) = files.first() {
            s.go(Page::File(path.clone()), tx);
        }
    })
}

// ---- shared pieces ----

fn press(key: impl Into<String>, label: &str, t: &Theme, f: impl Fn(&mut App, &mut Tx) + 'static) -> El {
    el().key(key).role("button").label(label).h(32.0).center().radius(4.0).hover(t.hover).press(t.on).press_scale(0.96).focusable(true).preserve_focus_on_press(true)
        .cursor(Cursor::Pointer).on_press_tx(f)
}

/// An icon with its name and keys in a tooltip. `on` is for a toggle that's switched on.
fn tool(key: &str, label: &str, keys: &str, i: &'static Icon, on: bool, t: &Theme, f: impl Fn(&mut App, &mut Tx) + 'static) -> El {
    let help = if keys.is_empty() { label.to_owned() } else { format!("{label}   {keys}") };
    press(key, label, t, f).w(32.0).help(help).child(icon(i, 16.0).color(if on { t.ink } else { t.muted }))
}

fn off(b: El, can: bool) -> El {
    if can { b } else { b.disabled(true).opacity(0.35) }
}

fn button(key: &str, label: &str, t: &Theme, f: impl Fn(&mut App, &mut Tx) + 'static) -> El {
    press(key, label, t, f).px(12.0).border(1.0, t.line).child(text(label).font(theme::LABEL).color(t.ink))
}

fn floating(t: &Theme) -> El {
    col().radius(6.0).fill(t.raised).border(1.0, t.line).shadow(16.0, 48.0, Color::BLACK.alpha(if t.dark { 0.5 } else { 0.16 }))
}

// ---- bar ----

/// On a Mac the window's own buttons sit over the top bar, so the first thing after them does.
fn bar(s: &App, cx: &Cx<App>, t: &Theme, w: f32) -> El {
    let inset = if cfg!(target_os = "macos") { cx.titlebar_inset() } else { 0.0 };
    // A new name, its date and what follows land together. Sliding, they'd cross.
    let mut left = row().key("bar-left").instant_changes().items_center().gap(2.0).grow(1.0).shrink().min_w(0.0).pl(inset + 8.0);
    if w >= SIDE_MIN {
        left = left.child(tool("sidebar", if s.sidebar { "Hide the sidebar" } else { "Show the sidebar" }, &format!("{MOD}\\"), &icons::SIDEBAR, s.sidebar, t, |s, tx| s.run(Command::Sidebar, tx)));
    }
    let date = match s.page {
        Page::Day(d) => Some(d),
        _ => None,
    };
    let can = |later| date.is_none_or(|d| s.journal.beside(d, later).is_some());
    left = left
        .child(off(tool("older", "Earlier day", &format!("{MOD}["), &icons::BACK, false, t, |s, tx| s.turn(false, tx)), can(false)))
        .child(off(tool("newer", "Later day", &format!("{MOD}]"), &icons::ON, false, t, |s, tx| s.turn(true, tx)), can(true)));
    if date != Some(journal::today()) {
        left = left.child(press("today", "Today", t, |s, tx| s.run(Command::Today, tx)).h(28.0).px(10.0).mx(6.0).border(1.0, t.line).help(format!("Go to today   {MOD}T"))
            .child(text("Today").font(theme::LABEL).color(t.ink)));
    }
    left = left.child(text(s.name()).key("name").font(theme::NAME).color(t.ink).ml(8.0).truncate().live_opacity(s.named.smooth(theme::MOVE)));
    // How you got here, once the start of the chain is off the side of the page.
    let view = if s.sidebar && w >= SIDE_MIN { w - SIDE_W } else { w } - GUTTER;
    if let Some(me) = s.me.filter(|&me| s.tree.has(me) && w >= 900.0 && layout::far(view, s.tree.columns(), s.tree.chain(me).len() - 1)) {
        let chain = s.tree.chain(me);
        let mut line = row().key("chain").items_center().ml(16.0).shrink().min_w(0.0).animated_changes().transition(Transition::opacity().springs(theme::FADE));
        for (n, &id) in chain[..chain.len() - 1].iter().enumerate() {
            if n > 0 {
                line = line.child(text("›").font(theme::SMALL).color(t.muted));
            }
            let words = s.tree[id].first_line().to_owned();
            line = line.child(press(format!("chain-{id}"), &words, t, move |s, tx| s.focus(id, Some(usize::MAX), tx)).h(28.0).px(6.0).shrink().min_w(28.0).max_w(170.0)
                .child(text(if words.is_empty() { "Empty".into() } else { words.clone() }).font(theme::SMALL).color(t.muted).truncate()));
        }
        left = left.child(line);
    }
    let mut right = row().items_center().gap(2.0);
    if matches!(s.page, Page::Note(_)) {
        right = right.child(tool("delete-note", "Delete this note", "", &icons::TRASH, false, t, |s, tx| s.run(Command::Delete, tx)));
    }
    let right = right
        .child(tool("fold", Command::Fold.label(s), &format!("{MOD}."), if s.fold { &icons::FOLD } else { &icons::FULL }, !s.fold, t,
            |s, tx| s.run(Command::Fold, tx)))
        .child(tool("search", "Search and commands", &format!("{MOD}K"), &icons::SEARCH, false, t, |s, tx| s.open_palette(tx)))
        .child(tool("keys", "Keyboard shortcuts", &format!("{MOD}/"), &icons::KEYS, s.keys, t, |s, tx| s.run(Command::Keys, tx)));
    row().key("bar").w_full().h(BAR_H).pr(8.0).window_drag().gap(12.0).items_center().fill(t.side).border_sides([0.0, 0.0, 1.0, 0.0], t.line).child(left).child(right)
}

// ---- sidebar ----

/// Notes over days. Each scrolls by itself, so however many there are of one, the other is there.
fn sidebar(s: &App, t: &Theme, h: f32) -> El {
    let now = journal::today();
    let version = (s.listed, t.dark, h.to_bits(), s.turned, s.path(), now.to_string());
    rune::memo("sidebar-list", version, || {
        let list = |key: &str, inner: El| col().key(key.to_owned()).w_full().min_h(0.0).shrink().scroll(ScrollSpec { stick_bottom: false }).child(inner);
        let add = press("new-note", "New note", t, |s, tx| s.run(Command::New, tx)).size(28.0, 28.0).help(format!("New note   {MOD}N")).child(icon(&icons::PLUS, 16.0).color(t.muted));
        let name = |name: &str| text(name.to_owned()).font(theme::TITLE).color(t.ink).grow(1.0);
        col().role("navigation").label("Notes and days").w(SIDE_W).h_full().fill(t.side).border_sides([0.0, 1.0, 0.0, 0.0], t.line)
            .transition(Transition::move_edge(Edge::Leading).fade_last(0.01).springs(theme::MOVES))
            .child(row().w_full().h(44.0).pl(16.0).pr(8.0).items_center().child(name("Notes")).child(add))
            .child(list("notes", notes(s, t)).max_h(h * 0.4))
            .child(row().w_full().h(44.0).mt(12.0).px(16.0).items_center().border_sides([1.0, 0.0, 0.0, 0.0], t.line).child(name("Days")))
            .child(list("days", days(s, t)).grow(1.0))
    })
}

fn entry(key: String, label: String, page: Page, s: &App, t: &Theme) -> El {
    let r = row().key(key).role("link").label(label).w_full().h(32.0).px(8.0).gap(8.0).items_center().radius(4.0).motion(Spring::NONE).hover(t.hover).press(t.on).focusable(true).cursor(Cursor::Pointer);
    let r = if s.page == page { r.fill(t.on) } else { r };
    r.on_press_tx(move |s: &mut App, tx| s.go(page.clone(), tx))
}

fn notes(s: &App, t: &Theme) -> El {
    let mut all: Vec<_> = s.journal.recent_notes().into_iter().map(|(path, note)| (path.clone(), note.name().to_owned())).collect();
    // One you've just started is there before there's anything in it.
    if let Page::Note(p) = &s.page
        && !s.journal.notes.contains_key(p)
    {
        all.insert(0, (p.clone(), s.name()));
    }
    let mut list = col().w_full().px(8.0).pb(8.0);
    if all.is_empty() {
        list = list.child(text("For anything that isn’t about a day.").font(theme::LABEL).color(t.muted).wrap().px(8.0).pb(4.0));
    }
    for (path, name) in all {
        let faint = name == journal::UNTITLED;
        list = list.child(entry(format!("note-{}", path.display()), name.clone(), Page::Note(path), s, t).child(text(name).font(theme::LABEL).color(if faint { t.muted } else { t.ink }).truncate().grow(1.0).min_w(0.0)));
    }
    list
}

fn days(s: &App, t: &Theme) -> El {
    let now = journal::today();
    let open = match s.page {
        Page::Day(d) => Some(d),
        _ => None,
    };
    let mut dates: Vec<Date> = s.journal.days.keys().rev().copied().collect();
    // Today is always there to go back to, and so is an empty day you're looking at.
    for d in [Some(now), open].into_iter().flatten() {
        if let Err(at) = dates.binary_search_by(|x| d.cmp(x)) {
            dates.insert(at, d);
        }
    }
    let mut list = col().w_full().px(8.0).pb(24.0);
    let mut month = None;
    for d in dates {
        if month != Some((d.year(), d.month())) {
            let first = month.is_none();
            month = Some((d.year(), d.month()));
            let form = if d.year() == now.year() { "%B" } else { "%B %Y" };
            list = list.child(text(d.strftime(form).to_string().to_uppercase()).font(theme::HEAD).color(t.muted).px(8.0).pt(if first { 0.0 } else { 20.0 }).pb(6.0));
        }
        let title = s.journal.days.get(&d).map_or("", |day| day.title.as_str());
        list = list.child(entry(format!("day-{d}"), format!("{}. {title}", journal::long(d)), Page::Day(d), s, t)
            .child(text(if d == now { "Today".into() } else { d.strftime("%a").to_string() }).font(theme::LABEL).color(if d == now { t.ink } else { t.muted }).w(40.0))
            .child(text(d.day().to_string()).font(theme::NUMBER).color(if open == Some(d) || d == now { t.ink } else { t.muted }).w(20.0))
            .child(text(if title.is_empty() { "Nothing yet" } else { title }).font(theme::LABEL).color(if title.is_empty() { t.muted } else { t.ink }).truncate().grow(1.0).min_w(0.0)));
    }
    list
}

// ---- page ----

/// `w` is the room for writing. The gutter comes after it.
fn page(s: &App, cx: &mut Cx<App>, t: &Theme, w: f32, h: f32) -> El {
    let columns = s.tree.columns();
    let widths = Widths::of(w, columns);
    s.still.set(cx.is_reduced_motion());
    s.caret.set(s.me.and_then(|me| cx.caret(&field_key(me))).map(|c| c[0]));
    let full: std::collections::HashMap<Id, f32> = s.tree.order().into_iter()
        .map(|id| (id, 2.0 * pad(s.tree.is_paragraph(id)) + cx.layout_size(&field_key(id)).map_or(2.0 * (MID - pad(s.tree.is_paragraph(id))), |z| z[1]))).collect();
    let folded = layout::rest(&s.tree, &|id| full[&id]);
    let (places, [wide, tall]) = layout::lay(&s.tree, widths, &|id| if s.is_open(id) { full[&id] } else { folded[&id] });
    // A long title pushes the writing down.
    let top = TOP + if matches!(s.page, Page::Note(_)) { cx.layout_size(TITLE).map_or(0.0, |z| (z[1] - theme::HEADING_LINE).max(0.0)) } else { 0.0 };
    let order = s.tree.order();
    let lit: Vec<Id> = match s.me.filter(|&me| s.tree.has(me)) {
        Some(me) => s.tree.chain(me).into_iter().chain(s.tree.under(me)).collect(),
        None => vec![],
    };
    let left = layout::left(w, columns);
    s.seen.set((w, s.seen.get().1));
    *s.tops.borrow_mut() = s.tree.paragraphs().iter().map(|id| (*id, top + places[id].y + places[id].h + places[id].slide)).collect();
    let sheet_w = w.max(left + wide + layout::edge(w));
    let h = if sheet_w > w { h - GUTTER } else { h };
    let sheet_h = (top + tall + h * 0.4).max(h);
    let mut sheet = el().key("sheet").w(sheet_w).h(sheet_h).on_press_tx(|s: &mut App, tx| s.let_go(tx));

    // ---- head ----
    if s.noise.is_none() {
        s.title.set(s.name());
    }
    let day = match s.page {
        Page::Day(d) => journal::long(d),
        Page::Note(_) => "Note".into(),
        Page::File(_) => "A page from elsewhere".into(),
    };
    // It stays put when the page slides along.
    let head_w = if columns == 1 { widths.entry } else { w - left - layout::edge(w) };
    let note = matches!(s.page, Page::Note(_));
    let head = col().key("head").absolute(left, 44.0).w(head_w).gap(10.0).motion(theme::MOVE);
    let head = if note { head.child(title(s, t, head_w.min(720.0))) } else {
        head.inert().child(text(s.name()).key("title").role("heading").label(s.name()).font(theme::DAY).color(t.ink).w_full().truncate().live_text(&s.title))
    };
    let head = head.child(text(day.to_uppercase()).font(theme::HEAD).color(t.muted).inert());

    // Under the entry is more entry.
    sheet = sheet.child(el().key("carry-on").a11y_hidden().absolute(left, top + tall).size(widths.entry, sheet_h - top - tall).cursor(Cursor::Text)
        .on_press_tx(|s: &mut App, tx| s.carry_on(tx)));

    // A page turns as one sheet: nothing on it makes an entrance of its own.
    let enter = |from: Transition| Transition::asymmetric(if s.whole { Transition::identity() } else { from }, Transition::opacity()).springs(theme::FADE);

    // A thought that starts a new column comes in from the right, just as far as the writing moves
    // over for it, so the two never cross.
    let deep = |id: &Id| s.tree.chain(*id).len() == columns;
    let opens = Some(order.iter().copied().filter(deep).collect::<Vec<_>>()).filter(|d| d.len() == 1 && columns > 1).map(|d| {
        let was = Widths::of(w, columns - 1);
        let end = layout::left(w, columns - 1) + was.entry + (columns - 2) as f32 * (GAP_X + was.thought);
        (d[0], (end + GAP_X - left - places[&d[0]].x).max(0.0))
    });
    let arrive = |id: Id, from: Transition| match opens {
        Some((new, by)) if new == id && by > 0.0 && !s.whole => Transition::asymmetric(Transition::offset(by, 0.0).combined(Transition::opacity()), Transition::opacity()).springs(rune::SpringPair::new(theme::MOVE, theme::FADE.exit)),
        _ => enter(from),
    };

    // ---- lines ----
    // Lit ones last, so they're never crossed by a plain one.
    for bright in [false, true] {
        for &id in &order {
            let p = places[&id];
            let (x, from) = (left + p.x + p.w + RAIL, top + p.mid());
            for &k in &s.tree[id].kids {
                if (lit.contains(&id) && lit.contains(&k)) != bright {
                    continue;
                }
                let to = top + places[&k].mid();
                // The first is level with where it came from, and so only the foot of an elbow.
                // All one shape, so a thought that becomes the first gets there smoothly.
                sheet = sheet.child(el().key(format!("wire-{k}")).a11y_hidden().inert().motion(theme::MOVE).absolute(x - WIRE / 2.0, from - WIRE / 2.0)
                    .size(GAP_X - RAIL + WIRE / 2.0, to - from + WIRE).border_sides([0.0, 0.0, WIRE, WIRE], if bright { t.ink } else { t.wire })
                    .corners([0.0, 0.0, 0.0, 4.0]).transition(arrive(k, Transition::opacity())));
            }
        }
    }

    // ---- blocks ----
    // Each lies over the ones after it, so a new one comes out from under what it follows.
    for (n, &id) in order.iter().enumerate() {
        let p = places[&id];
        let mut b = block(s, t, id, p.w, (!s.is_open(id)).then_some((p.h, p.h < full[&id])), &lit);
        // One too tall for the window has to scroll, or its end could never be read.
        if p.slide > 0.0 && p.h + 2.0 * HOLD < h {
            b = b.sticky_top(HOLD);
        }
        // The first thought comes out of what it came from, and any other from the one before it.
        let first = !s.tree.is_paragraph(id) && s.tree.before(id).is_none();
        let from = if first { Transition::offset(-12.0, 0.0) } else { Transition::offset(0.0, -12.0) };
        sheet = sheet.child(el().key(format!("at-{id}")).absolute(left + p.x, top + p.y).size(p.w, p.h + p.slide).items_start().motion(theme::MOVE).paint_order((order.len() - n).min(i16::MAX as usize) as i16)
            .transition(arrive(id, from.combined(Transition::opacity())))
            .child(b));
    }
    if let Some(hint) = hint(s, t, w, &places, left, top) {
        sheet = sheet.child(hint);
    }

    let (scroll, thumb, across) = (s.scroll.clone(), s.thumb.clone(), s.across.clone());
    let (room, span) = (h - 8.0, w - 8.0);
    let bar_w = (span * w / sheet_w).max(32.0);
    let bar_h = (room * h / sheet_h).max(32.0);
    let seen = s.seen.clone();
    // Down the day, and inside that, along a chain of thought.
    let (bars, bars2) = (s.bars.clone(), s.bars.clone());
    let slide = if s.later { 24.0 } else { -24.0 };
    let turn = Transition::asymmetric(Transition::offset(slide, 0.0).combined(Transition::opacity()), Transition::opacity());
    // Every page is its own, so turning to another never moves one day's writing into the next.
    let named = s.named.clone();
    let view = el().key(format!("view-{}", s.turned)).absolute(0.0, 0.0).w_full().h(h).clip_fade(0.0, 0.0, 0.0, if sheet_w > w { 24.0 } else { 0.0 }).transition(turn).transition_motion(theme::MOVE, Spring::new(0.1, 0.0)).child(
        el().key("page").w_full().h_full().scroll(ScrollSpec { stick_bottom: false }).scroll_margin(48.0)
            .on_scroll_offset(move |at| {
                if at.offset[1] != scroll.replace(at.offset[1]) {
                    bars.pulse(1.0, 0.0, LINGER);
                }
                named.set(if at.offset[1] > GONE { 1.0 } else { 0.0 });
                thumb.set([0.0, at.offset[1] / at.max[1].max(1.0) * (room - bar_h)]);
            })
            .child(dots(s, t, w + GUTTER))
            .child(head.paint_order(i16::from(note)))
            .child(el().key("across").w(w).h(sheet_h).scroll_x().scroll_margin(48.0).scroll_edge_fade(24.0)
                .on_scroll_offset(move |at| {
                    if at.offset[0] != seen.get().1 {
                        bars2.pulse(1.0, 0.0, LINGER);
                    }
                    seen.set((seen.get().0, at.offset[0]));
                    across.set([at.offset[0] / at.max[0].max(1.0) * (span - bar_w), 0.0]);
                })
                .child(sheet)),
    );
    let mut frame = el().key("frame").grow(1.0).shrink().min_w(0.0).h_full().clip_soft(0.0).child(view);
    let overlay = cx.overlay_scroll_bars();
    let grip = |key: &str| {
        let g = el().key(key.to_owned()).a11y_hidden().radius(3.0).fill(t.ink.alpha(0.18)).hover(t.ink.alpha(0.32)).paint_order(4);
        if overlay { g.live_opacity(s.bars.smooth(Spring::new(0.12, 0.0)).rest(Spring::new(0.4, 0.0))) } else { g }
    };
    if sheet_w > w {
        frame = frame.child(grip("scroll-across").pin(Some(4.0), None, None, Some(3.0)).size(bar_w, 6.0).live_offset(&s.across).on_drag(move |s: &mut App, d, tx| {
            if d.phase == rune::Phase::Down {
                d.data = s.seen.get().1;
            }
            tx.scroll_to_instant("across", (d.data + d.dx * (sheet_w - w) / (span - bar_w)).clamp(0.0, sheet_w - w), 0.0);
        }));
    }
    if top + tall > h {
        frame = frame.child(
            grip("scroll-bar").pin(None, Some(4.0), Some(3.0), None).size(6.0, bar_h).live_offset(&s.thumb)
                .on_drag(move |s: &mut App, d, tx| {
                    if d.phase == rune::Phase::Down {
                        d.data = s.scroll.get();
                    }
                    tx.scroll_to_instant("page", 0.0, (d.data + d.dy * (sheet_h - h) / (room - bar_h)).clamp(0.0, sheet_h - h));
                }),
        );
    }
    frame
}

/// The field of dots behind the name of the day. Where shaders can't run it's just the page.
fn dots(s: &App, t: &Theme, w: f32) -> El {
    let shader = rune::ElementShader::new(include_str!("dots.wgsl")).uniforms(rune::ShaderUniforms::new().color(t.page).color(t.speck).color(t.ink).live_vec2(&s.pointer));
    el().key("dots").a11y_hidden().inert().absolute(0.0, 0.0).size(w, FIELD).fill(t.page).shader(shader)
}

/// One block of writing: a paragraph of the entry, or a thought.
/// The entry has no boxes round it, so it reads like any other page. `folded` is how tall to make
/// a thought that isn't open, and whether that cuts it short.
fn block(s: &App, t: &Theme, id: Id, w: f32, folded: Option<(f32, bool)>, lit: &[Id]) -> El {
    let node = &s.tree[id];
    let paragraph = node.parent == ROOT;
    let here = s.me == Some(id);
    let is_lit = lit.contains(&id);
    let pad = pad(paragraph);
    // While you're in a thought, what it has nothing to do with steps back.
    let in_thought = s.me.is_some_and(|me| s.tree.has(me) && !s.tree.is_paragraph(me));
    // Thoughts beside it came from the same place, so they stay.
    let parallel = s.me.is_some_and(|me| s.tree.has(me) && s.tree[me].parent == node.parent && !paragraph);
    let shown = if is_lit || parallel || !in_thought { 1.0 } else { 0.4 };
    let side = if paragraph { 0.0 } else { 14.0 };
    let words = field(s, t, id, w - 2.0 * side).opacity(shown).opacity_motion(theme::MOVE);
    let mut words = col().key("words").w(w).px(side).py(pad).child(words);
    if !paragraph {
        // Cut off at the block's edge, for while it opens or closes. The last line there's room
        // for fades, to show that there's more.
        words = words.clip_fade(0.0, 0.0, 0.0, if folded.is_some_and(|f| f.1) { theme::NOTE_LINE + pad } else { 0.0 });
    }
    if let Some((h, _)) = folded {
        words = words.h(h).inert();
    }
    // Brightest here, then where this came from and everything it led to.
    let ring = if here { t.ink } else if is_lit { t.near } else { t.line };
    let mut b = col().key(block_key(id)).w(w).child(words);
    if !paragraph {
        b = b.radius(4.0).fill(t.block).border(if here { 2.0 } else { 1.0 }, ring);
    }
    if folded.is_some() {
        b = b.role("button").label(node.first_line().to_owned()).focusable(true).cursor(Cursor::Text).hover(t.hover).on_press_tx(move |s: &mut App, tx| s.press(id, tx));
    }
    if !node.kids.is_empty() {
        // Clear of the words, which have no box to keep them in.
        let gap = if paragraph { 10.0 } else { 0.0 };
        let color = if is_lit && node.kids.iter().any(|k| lit.contains(k)) { t.ink } else { t.wire };
        b = b.child(el().a11y_hidden().inert().absolute(w + gap, MID - WIRE / 2.0).size(RAIL - gap + WIRE / 2.0, WIRE).fill(color));
    }
    if here && s.hands && !(node.is_blank() && node.kids.is_empty()) {
        // Each one sits where the new block will go.
        let dot = |key: &str, label: &str, keys: &str, i: &'static Icon, f: fn(&mut App, Id, &mut Tx)| {
            press(format!("{key}-{id}"), label, t, move |s, tx| f(s, id, tx)).size(20.0, 20.0).radius(10.0).fill(t.raised).border(1.0, t.wire).hover_border(t.ink)
                .tab_index(-1).press_scale(0.88).transition(Transition::scale(0.7).allow_small_scale().springs(theme::FADE)).enter_delay(0.16).help(format!("{label}   {keys}")).paint_order(3).child(icon(i, 12.0).color(t.ink))
        };
        // Beside a paragraph it's out in the margin, clear of the words.
        b = b.child(dot("led", "A thought this led to", "Tab", &icons::PLUS, App::led_to).pin(None, Some(MID - 10.0), Some(if paragraph { -24.0 } else { -10.0 }), None));
        if !paragraph {
            b = b.child(dot("beside", "Another beside it", "Enter", &icons::PLUS, App::beside).pin(Some(16.0), None, None, Some(-10.0)))
                .child(dot("delete", "Delete", &format!("{MOD}Shift Backspace"), &icons::TRASH, App::delete).pin(None, None, Some(16.0), Some(-10.0)));
        }
    }
    b
}

fn field(s: &App, t: &Theme, id: Id, w: f32) -> El {
    let node = &s.tree[id];
    let paragraph = node.parent == ROOT;
    let hint = match (paragraph, s.tree.is_blank(), &s.page) {
        (false, ..) => "A thought",
        (true, true, Page::Day(d)) if *d == journal::today() => "What happened today?",
        (true, true, Page::Day(_)) => "What happened?",
        (true, true, _) => "Start writing",
        (true, false, Page::Day(_)) => "And then…",
        _ => "",
    };
    rune::memo(field_key(id), (&node.body, t.dark, w.to_bits(), hint), || {
        let body = &node.body;
        let input = text_input(body, if paragraph { theme::TEXT } else { theme::NOTE }).key(field_key(id)).label(if paragraph { "Entry" } else { "Thought" }).w(w).color(t.ink)
            .rich_style(RichStyle { code_fg: None, code_bg: t.ink.alpha(0.08), code_block_bg: t.ink.alpha(0.06), link: t.ink, quote_bar: t.wire, marker: Some(t.muted) })
            .caret_color(t.ink).caret_style(caret()).selection_color(t.selection).placeholder(hint, t.muted).return_inserts_newline(true).spellcheck(true).no_focus_ring()
            .on_edit(edit_access(move |s: &mut App| s.field(id)))
            .on_input_key(move |s: &mut App, ev, tx| s.key(id, ev, tx))
            .on_input_change(move |s: &mut App, tx| s.typed(id, tx))
            .on_input_selection(|s: &mut App, _| s.caret_moved())
            .on_input_paste(move |s: &mut App, content, tx| s.paste(id, content.text(), tx))
            .on_focus_change(move |s: &mut App, on, tx| {
                if on {
                    s.entered(id, tx);
                }
            })
            .on_input_press(move |s: &mut App, press, tx| {
                let url = press.glyph_offset().filter(|_| press.mods().cmd).and_then(|at| {
                    let found = s.tree[id].body.marks().iter().find(|m| m.range().contains(&at) && m.mark.link_url().is_some())?;
                    found.mark.link_url().map(str::to_owned)
                });
                url.is_some_and(|url| tx.open_url(&url).is_ok())
            });
        // Space between the paragraphs of one block, which the text itself doesn't hold.
        body.paragraphs().windows(2).fold(input, |input, pair| {
            let together = pair[1].soft_break || (pair[0].block.is_list() && pair[1].block.is_list()) || (pair[0].block == pair[1].block && pair[0].block != Block::Paragraph);
            if together { input } else { input.line_widget(pair[0].range.end, 10.0, el().inert()) }
        })
    })
}

fn pad(paragraph: bool) -> f32 {
    if paragraph { ENTRY_PAD } else { THOUGHT_PAD }
}

/// A note's title, which wraps when it's long.
fn title(s: &App, t: &Theme, w: f32) -> El {
    text_input(&s.head, theme::HEADING).key(TITLE).label("Title").w(w).color(t.ink).caret_color(t.ink).caret_style(caret()).selection_color(t.selection)
        .placeholder(journal::UNTITLED, t.muted).spellcheck(true).no_focus_ring().on_edit(|s: &mut App| &mut s.head)
        .on_input_key(|s: &mut App, ev, tx| s.title_key(ev, tx))
        .on_input_change(|s: &mut App, tx| s.title_typed(tx))
        .on_focus_change(|s: &mut App, on, _| {
            if on {
                s.entered_title();
            }
        })
}

/// Out in the margin of the first paragraph of a page, until it branches.
fn hint(s: &App, t: &Theme, w: f32, places: &std::collections::HashMap<Id, layout::Place>, left: f32, top: f32) -> Option<El> {
    let me = s.me.filter(|&me| s.tree.has(me))?;
    if s.tree.order().len() > 1 || s.tree[me].is_blank() {
        return None;
    }
    let p = places[&me];
    let x = left + p.w + 32.0;
    if x + 130.0 > w {
        return None;
    }
    Some(row().key("hint").role("button").label("Add a thought this led to").absolute(x, top + p.mid() - 14.0).h(28.0)
        .px(6.0).gap(8.0).items_center().radius(4.0).hover(t.hover).cursor(Cursor::Pointer).preserve_focus_on_press(true)
        .transition(Transition::opacity()).enter_delay(0.5).on_press_tx(move |s: &mut App, tx| s.led_to(me, tx))
        .child(cap("Tab", t)).child(text("to branch").font(theme::LABEL).color(t.muted)))
}

fn caret() -> CaretStyle {
    CaretStyle::new().width(2.0).inset(1.0).radius(1.0)
}

fn cap(key: &str, t: &Theme) -> El {
    el().px(6.0).h(20.0).center().radius(3.0).border(1.0, t.line).child(text(key.to_owned()).font(theme::SMALL).color(t.muted))
}

// ---- over the page ----

fn toast(s: &App, t: &Theme, w: f32) -> Option<El> {
    let toast = s.toast.as_ref()?;
    let line = row().key("toast").role("status").max_w(w - 32.0).min_h(48.0).pl(16.0).pr(8.0).py(8.0).gap(8.0).items_center().radius(6.0).fill(t.raised).border(1.0, t.line)
        .shadow(8.0, 32.0, Color::BLACK.alpha(if t.dark { 0.4 } else { 0.12 }))
        .child(text(toast.text.clone()).font(theme::LABEL).color(t.ink).wrap().shrink().min_w(0.0).mr(8.0));
    let line = match toast.act {
        Some(Act::Undo | Act::Restore(..)) => line.child(button("toast-undo", "Undo", t, |s, tx| s.act(true, tx))),
        Some(Act::Conflict) => line.child(button("toast-theirs", "Use theirs", t, |s, tx| s.act(false, tx))).child(button("toast-mine", "Keep mine", t, |s, tx| s.act(true, tx))),
        None => line,
    };
    let line = if matches!(toast.act, Some(Act::Conflict)) { line } else { line.child(tool("toast-close", "Dismiss", "", &icons::CLOSE, false, t, |s, _| s.toast = None)) };
    Some(row().key("toast-place").transition(Transition::offset(0.0, 16.0).combined(Transition::scale(0.96)).springs(theme::FADE)).pin(Some(0.0), None, Some(0.0), Some(20.0)).justify_center().child(line))
}

fn shade() -> El {
    el().key("shade").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).fill(Color::BLACK.alpha(0.3)).transition(Transition::opacity().springs(theme::FADE))
}

fn palette(s: &App, t: &Theme, w: f32, h: f32) -> El {
    let Some(p) = &s.palette else { return el() };
    let offers = s.offers();
    let at = p.at.min(offers.len().saturating_sub(1));
    let pw = 600.0f32.min(w - 32.0);
    let mut list = col().w_full().padding(6.0);
    for (n, go) in offers.iter().enumerate() {
        let (face, label, note) = match go {
            Go::Open(Page::Day(d)) => (&icons::DAY, journal::long(*d), s.journal.days.get(d).map_or("Nothing written".into(), |day| day.title.clone())),
            Go::Open(page) => (&icons::NOTE, called(s, page), "Note".into()),
            Go::Block(page, i) => {
                let text = match page {
                    Page::Day(d) => s.journal.days.get(d),
                    Page::Note(n) | Page::File(n) => s.journal.notes.get(n).map(|n| &n.text),
                };
                (&icons::THOUGHT, around(text.map_or("", |t| &t.blocks[*i]), &p.query.text), called(s, page))
            }
            Go::Run(c) => (&icons::RUN, c.label(s).to_owned(), shortcut(*c)),
        };
        let pick = go.clone();
        let mut r = row().key(format!("offer-{n}")).role("option").label(label.clone()).w_full().h(36.0).px(10.0).gap(10.0).items_center().radius(4.0).motion(Spring::NONE).cursor(Cursor::Pointer)
            .on_hover(move |s: &mut App| {
                if let Some(p) = &mut s.palette {
                    p.at = n;
                }
            })
            .on_press_tx(move |s: &mut App, tx| s.choose(pick.clone(), tx))
            .child(icon(face, 16.0).color(t.muted))
            .child(text(label).font(theme::LABEL).color(t.ink).truncate().grow(1.0).min_w(0.0))
            .child(text(note).font(theme::SMALL).color(t.muted).truncate().max_w(pw * 0.4));
        if n == at {
            r = r.fill(t.on);
        }
        list = list.child(r);
    }
    if offers.is_empty() {
        list = list.child(text("Nothing matches. Try fewer words, or a date like “dec 3”.").font(theme::LABEL).color(t.muted).px(10.0).py(10.0));
    }
    floating(t).key("palette").role("dialog").label("Search").w(pw).max_h(h * 0.7).absolute((w - pw) / 2.0, (h * 0.12).max(16.0))
        .transition(Transition::scale(0.96).springs(theme::FADE)).modal_tx(true, |s: &mut App, tx| s.close_palette(tx))
        .child(row().w_full().h(52.0).px(16.0).gap(10.0).items_center().border_sides([0.0, 0.0, 1.0, 0.0], t.line)
            .child(icon(&icons::SEARCH, 16.0).color(t.muted))
            .child(text_input(&p.query, theme::TITLE.lh(20.0)).key("query").label("Search").single_line().grow(1.0).min_w(0.0).color(t.ink).caret_color(t.ink).caret_style(caret()).selection_color(t.selection)
                .placeholder("Search your writing, or go to a day", t.muted).no_focus_ring().on_edit(|s: &mut App| s.query())
                .on_input_change(|s: &mut App, tx| {
                    if let Some(p) = &mut s.palette {
                        p.at = 0;
                    }
                    tx.scroll_to_instant("offers", 0.0, 0.0);
                })))
        .child(col().key("offers").role("listbox").w_full().shrink().min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(list))
}

fn called(s: &App, page: &Page) -> String {
    match page {
        Page::Day(d) => journal::name(*d),
        Page::Note(p) | Page::File(p) => s.journal.notes.get(p).map_or(journal::UNTITLED, |n| n.name()).to_owned(),
    }
}

fn shortcut(c: Command) -> String {
    match c {
        Command::New => format!("{MOD}N"),
        Command::Today => format!("{MOD}T"),
        Command::Fold => format!("{MOD}."),
        Command::Sidebar => format!("{MOD}\\"),
        Command::Keys => format!("{MOD}/"),
        _ => String::new(),
    }
}

/// The part of `text` around the first word searched for, on one line.
fn around(text: &str, query: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let word = query.split_whitespace().next().unwrap_or("").to_lowercase();
    let at = line.char_indices().position(|(i, _)| line[i..].to_lowercase().starts_with(&word)).unwrap_or(0);
    if at <= 40 {
        return line;
    }
    let tail: String = line.chars().skip(at - 24).collect();
    format!("…{}", tail.split_once(' ').map_or(tail.as_str(), |t| t.1))
}

fn keys(t: &Theme, w: f32, h: f32) -> El {
    let groups: [(&str, &[(&str, &str)]); 4] = [
        ("Writing", &[("Enter", "Next paragraph, or another thought beside this one"), ("Tab", "A thought this led to"), ("Enter on an empty thought", "Step back out"), ("Shift Enter", "New line in the same block"), ("- and a space", "A list. Tab at the start of an item nests it")]),
        ("Getting around", &[("Arrow keys", "Through the page, as it looks"), ("Shift Tab", "Back to what this came from"), ("Esc", "Let go, and see everything")]),
        ("Rearranging", &[(if cfg!(target_os = "macos") { "Option and an arrow" } else { "Alt and an arrow" }, "Move this, with everything it led to"), ("{}Shift Backspace", "Delete it"), ("{}Z", "Undo anything")]),
        ("Journal", &[("{}N", "New note"), ("{}K", "Search, or go to a day"), ("{}[   {}]", "Earlier or later day"), ("{}T", "Today"), ("{}.", "Fold or unfold long thoughts"), ("{}+   {}−", "Text size")]),
    ];
    let mut body = col().w_full().padding(20.0).gap(20.0);
    for (name, rows) in groups {
        let mut g = col().w_full().gap(6.0).child(text(name.to_uppercase()).font(theme::HEAD).color(t.muted).pb(2.0));
        for (key, does) in rows {
            g = g.child(row().w_full().gap(16.0).items_center().child(text(*does).font(theme::LABEL).color(t.ink).wrap().grow(1.0).min_w(0.0)).child(cap(&key.replace("{}", MOD), t)));
        }
        body = body.child(g);
    }
    let dw = 520.0f32.min(w - 32.0);
    let dh = (h - 64.0).min(620.0);
    floating(t).key("keys-dialog").role("dialog").label("Keyboard shortcuts").w(dw).max_h(dh).absolute((w - dw) / 2.0, ((h - dh) / 2.0).max(16.0))
        .transition(Transition::scale(0.96).springs(theme::FADE)).modal(true, |s: &mut App| s.keys = false)
        .child(row().w_full().h(52.0).pl(20.0).pr(10.0).items_center().border_sides([0.0, 0.0, 1.0, 0.0], t.line).child(text("Keyboard shortcuts").font(theme::TITLE).color(t.ink).grow(1.0))
            .child(tool("keys-close", "Close", "Esc", &icons::CLOSE, false, t, |s, _| s.keys = false)))
        .child(col().key("keys-scroll").w_full().shrink().min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(body))
}
