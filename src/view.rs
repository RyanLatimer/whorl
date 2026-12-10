//! What the window shows: a bar, the list of notes and days, and the page.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use jiff::civil::Date;
use rune::{
    Block, CaretStyle, Color, Cursor, Cx, Edge, El, HelpLook, Icon, PillStyle, RichStyle, ScrollSpec, Span, Spring, SurfaceFit, TextEdit, TextHighlight, Transition, Tx, col,
    edit_access, el, icon, row, text, text_input,
};

use crate::app::{AGAIN, Act, App, Command, FIND, Go, Item, LISTS, NAMING, Naming, On, PASS, Page, REPLACE, SYNC_SERVER, SYNC_TOKEN, SYNC_VAULT, ServerUpdate, SyncStatus, TITLE, UNLOCK, Updates, VaultDialog, block_key, field_key, here_key, vault_name};
use crate::history::{self, Change};
use crate::journal::Backlink;
use crate::{format, icons, journal, map, map_view, search, stats, task, update};
use crate::format::Notes;
use rune_kit::markdown::{Markdown, MarkdownStyle};
use crate::layout::{self, ENTRY_PAD, GAP_X, MID, RAIL, SIDE, THOUGHT_PAD, Widths};
use crate::theme::{self, Theme};
use crate::tree::{Id, ROOT, Tree};

pub const FONTS: &[&[u8]] = &[
    include_bytes!("../assets/fonts/Geist.ttf"),
    include_bytes!("../assets/fonts/GeistMono.ttf"),
    include_bytes!("../assets/fonts/Geist-Italic.ttf"),
    include_bytes!("../assets/fonts/GeistPixel-Circle.ttf"),
];

/// Which notes are nested under which page, as the sidebar shows them.
type Branches = HashMap<Page, Vec<PathBuf>>;

/// How far in a note made from a thought steps under the page it came from.
const STEP: f32 = 24.0;
const MOST_STEPS: f32 = 3.0 * STEP;

pub const BAR_H: f32 = 48.0;
/// Everything in the sidebar's lists is this tall, and so a list never ends part of the way
/// through a name.
pub const ROW_H: f32 = 32.0;
pub const SIDE_W: f32 = 264.0;
/// As narrow and as wide as the sidebar can be dragged, and what that has to leave for the page.
const SIDE_RANGE: [f32; 2] = [200.0, 520.0];
const SIDE_LEAVES: f32 = 500.0;
/// Below this the sidebar would leave too little room to write beside it.
const SIDE_MIN: f32 = 760.0;
/// The name of the page goes here, over a field of dots, and scrolls away with it.
const TOP: f32 = 152.0;
const FIELD: f32 = BAR_H + 154.0;
/// A picture is decoded this big at most, in points, and scaled down to fit its block: no taller
/// than `PICTURE_MAX`, and no shorter than `PICTURE_MIN` however wide it is. One that's missing
/// shows a line of what's missing.
const PICTURE_PT: f32 = 1200.0;
const PICTURE_MAX: f32 = 560.0;
const PICTURE_MIN: f32 = 48.0;
const PICTURE_MISSING: f32 = 32.0;
/// Where the pointer is when it's nowhere near the dots.
pub const AWAY: [f32; 2] = [-999.0, -999.0];
/// How far the page scrolls before the bar takes over the name.
const GONE: f32 = 72.0;
/// How far from the top a block holds while what it led to scrolls past.
const HOLD: f32 = 16.0;
const WIRE: f32 = 1.0;
/// The notes at the foot of the entry: the space above them, and what each takes before its text.
const FOOT_TOP: f32 = 40.0;
const FOOT_NOTE: f32 = 28.0;
/// Kept clear for the scroll bars, so they never lie over the writing.
const GUTTER: f32 = 12.0;
/// How long scroll bars stay after the page stops.
const LINGER: std::time::Duration = std::time::Duration::from_millis(900);
const MOD: &str = if cfg!(target_os = "macos") { "⌘" } else { "Ctrl " };

pub fn view(s: &App, cx: &mut Cx<App>) -> El {
    // On top of the text size set for the whole system.
    let zoom = s.zoom * cx.system_text_scale();
    cx.zoom(zoom);
    if cfg!(target_os = "macos") {
        cx.titlebar_height(BAR_H * zoom);
    }
    let t = Theme::new(s.dark.unwrap_or(cx.system_dark()));
    s.drawn_dark.set(t.dark);
    cx.foreground(t.ink);
    cx.focus_ring(2.0, 2.0, t.ink);
    cx.help_look(HelpLook::system(t.dark).fill(t.raised).ink(t.ink).ring(1.0, t.line).radius(6.0).font(theme::SMALL));
    let (w, h) = cx.window_size();
    // Until the passphrase is given, nothing of the vault is drawn.
    if s.journal.is_locked() {
        return lock_screen(s, &t, w, h);
    }
    let side = s.sidebar && w >= SIDE_MIN;

    let mut body = row().key("body").w_full().grow(1.0).min_h(0.0).motion(theme::MOVE);
    if side {
        body = body.child(sidebar(s, &t, side_w(s, w), h - BAR_H));
    }
    let room = if side { w - side_w(s, w) } else { w };
    body = body.child(if s.map.is_some() {
        map_view::map(s, &t, room, h - BAR_H)
    } else if s.home {
        home(s, &t, room - GUTTER, h - BAR_H)
    } else {
        page(s, cx, &t, room - GUTTER, h - BAR_H)
    });
    // The field of dots is the page's, so it goes with the page.
    let field = if s.map.is_some() || s.home { el() } else { dots(s, &t, w) };
    // Whether the writing is checked is the field's own choice, so the menu of a field can say so.
    let mut root = col().key("root").w_full().h_full().fill(t.page).on_spellcheck(s.spelling, |s: &mut App, on, _: &mut Tx| s.set_spelling(on))
        .child(field).child(bar(s, cx, &t, w)).child(body);
    if side {
        let (at, most) = (side_w(s, w), side_most(w));
        // The line itself is too thin to get hold of.
        root = root.child(el().key("side-edge").a11y_hidden().absolute(at - 5.0, 0.0).size(9.0, h).pl(4.0).cursor(Cursor::ResizeEw).motion(Spring::NONE).hover(t.hover)
            .on_drag(move |s: &mut App, d, tx| {
                if d.phase == rune::Phase::Down {
                    d.data = at;
                }
                s.set_side((d.data + d.dx).clamp(SIDE_RANGE[0], most), d.phase == rune::Phase::Up);
                tx.instant();
            })
            .on_double_press(|s: &mut App| s.set_side(SIDE_W, true)));
    }
    if s.find.is_some() {
        root = root.child(find_bar(s, &t, w));
    }
    if let Some(toast) = toast(s, &t, w) {
        root = root.child(toast);
    }
    if s.palette.is_some() || s.keys || s.settings || s.versions.is_some() || s.vault.is_some() || s.stats.is_some() {
        root = root.child(shade());
    }
    if s.palette.is_some() {
        root = root.child(palette(s, &t, w, h));
    }
    if s.keys {
        root = root.child(keys(&t, w, h));
    }
    if s.settings {
        root = root.child(settings(s, &t, w, h));
    }
    if let Some(versions) = versions(s, &t, w, h) {
        root = root.child(versions);
    }
    if s.vault.is_some() {
        root = root.child(vault_dialog(s, &t, w, h));
    }
    if let Some(year) = s.stats {
        root = root.child(statistics(s, &t, w, h, year));
    }
    if let Some(menu) = menu(s, &t, w, h) {
        root = root.child(menu);
    }
    let bars = s.bars.clone();
    root.on_pointer_move_local(move |s: &mut App, at, tx| {
        bars.pulse(1.0, 0.0, LINGER);
        s.touched = tx.clock();
        // The dots near it light up.
        let y = at.y + s.scroll.get();
        s.pointer.set(if y < FIELD + 110.0 && !s.still.get() { [at.x, y] } else { AWAY });
        if std::mem::replace(&mut s.hands, true) {
            tx.live_only();
        }
    })
    .on_magnify(|s: &mut App, e, tx| {
        s.pinched(e.delta);
        tx.instant();
        true
    })
    .on_drop_files(|s: &mut App, files, tx| s.dropped(files, tx))
}

fn side_most(w: f32) -> f32 {
    (w - SIDE_LEAVES).clamp(SIDE_RANGE[0], SIDE_RANGE[1])
}

/// How wide the sidebar is in a window `w` wide.
fn side_w(s: &App, w: f32) -> f32 {
    s.side_w.clamp(SIDE_RANGE[0], side_most(w)).round()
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

/// One of home's actions, flush with its heading like the recent notes: what it does, and the
/// keys for it when there are keys.
fn action(key: &str, label: &str, keys: &str, t: &Theme, f: impl Fn(&mut App, &mut Tx) + 'static) -> El {
    press(key, label, t, f).w_full().h(32.0).items_center()
        .child(text(label.to_owned()).font(theme::LABEL).color(t.ink).grow(1.0))
        .child(if keys.is_empty() { el() } else { cap(keys, t) })
}

fn floating(t: &Theme) -> El {
    col().radius(6.0).fill(t.raised).border(1.0, t.line).shadow(16.0, 48.0, Color::BLACK.alpha(if t.dark { 0.5 } else { 0.16 }))
}

// ---- bar ----

/// On a Mac the window's own buttons sit over the top bar, so the first thing after them does.
fn bar(s: &App, cx: &Cx<App>, t: &Theme, w: f32) -> El {
    let inset = if cfg!(target_os = "macos") { cx.titlebar_inset() } else { 0.0 };
    // A new name, its date and what follows land together. Sliding, they'd cross.
    let mut left = row().key("bar-left").instant_changes().items_center().gap(2.0).grow(1.0).shrink().min_w(0.0);
    // The top of the sidebar, with the button for it. What's about the page starts over the page.
    let side = s.sidebar && w >= SIDE_MIN;
    let mut corner = row().key("bar-side").h_full().w(if side { side_w(s, w) } else { inset + if w >= SIDE_MIN { 42.0 } else { 8.0 } }).pl(inset + 8.0).items_center().motion(theme::MOVE);
    if side {
        corner = corner.fill(t.side).border_sides([0.0, 1.0, 0.0, 0.0], t.line);
    }
    if w >= SIDE_MIN {
        corner = corner.child(tool("sidebar", if s.sidebar { "Hide sidebar" } else { "Show sidebar" }, &format!("{MOD}\\"), &icons::SIDEBAR, s.sidebar, t, |s, tx| s.run(Command::Sidebar, tx)).fill(t.page));
    }
    let date = match s.page {
        Page::Day(d) => Some(d),
        _ => None,
    };
    let can = |later| date.is_none_or(|d| s.journal.beside(d, later).is_some());
    // The dots stop short of the buttons, so they're easy to make out.
    let clear = |key: &str| row().key(key.to_owned()).items_center().gap(2.0).radius(4.0).fill(t.page);
    let mut days = clear("bar-left-days");
    if !s.home {
        days = days
            .child(off(tool("older", "Earlier day", &format!("{MOD}["), &icons::BACK, false, t, |s, tx| s.turn(false, tx)), can(false)))
            .child(off(tool("newer", "Later day", &format!("{MOD}]"), &icons::ON, false, t, |s, tx| s.turn(true, tx)), can(true)));
    }
    if !s.home && date != Some(journal::today()) {
        days = days.child(press("today", "Today", t, |s, tx| s.run(Command::Today, tx)).h(28.0).px(10.0).mx(6.0).border(1.0, t.line).help(format!("Today   {MOD}T"))
            .child(text("Today").font(theme::LABEL).color(t.ink)));
    }
    left = left.child(days).child(text(if s.home { "Home".into() } else { s.name() }).key("name").font(theme::NAME).color(t.ink).ml(8.0).truncate().live_opacity(s.named.smooth(theme::MOVE)));
    // How you got here, once the start of the chain is off the side of the page.
    let view = if s.sidebar && w >= SIDE_MIN { w - side_w(s, w) } else { w } - GUTTER;
    if let Some(me) = s.me.filter(|&me| s.tree.has(me) && w >= 900.0 && layout::far(view, s.shown().columns(), s.tree.depth(me))) {
        let chain = s.tree.chain(me);
        let mut line = row().key("chain").items_center().ml(16.0).shrink().min_w(0.0).animated_changes().transition(Transition::opacity().springs(theme::FADE));
        for (n, &id) in chain[..chain.len() - 1].iter().enumerate() {
            if n > 0 {
                line = line.child(text("›").font(theme::SMALL).color(t.muted));
            }
            let words = s.tree[id].first_line().to_owned();
            let name = if !words.is_empty() {
                words.clone()
            } else if s.tree.picture(id).is_some() {
                "Picture".into()
            } else {
                "Empty".into()
            };
            line = line.child(press(format!("chain-{id}"), &words, t, move |s, tx| s.focus(id, Some(usize::MAX), tx)).h(28.0).px(6.0).shrink().min_w(28.0).max_w(170.0)
                .child(text(name).font(theme::SMALL).color(t.muted).truncate()));
        }
        left = left.child(line);
    }
    let mut right = clear("bar-right");
    // A day with nothing written has no file to delete.
    let deletable = match &s.page {
        Page::Note(_) => true,
        Page::Day(d) => s.journal.days.contains_key(d),
        Page::File(_) => false,
    };
    if deletable && !s.home {
        let label = if matches!(s.page, Page::Day(_)) { "Delete day" } else { "Delete note" };
        right = right.child(tool("delete-note", label, "", &icons::TRASH, false, t, |s, tx| s.run(Command::Delete, tx)));
    }
    if !s.home {
        right = right
            .child(off(tool("alone", Command::Alone.label(s), &format!("{MOD}E"), if s.alone { &icons::ALONE } else { &icons::BRANCHED }, s.alone, t, |s, tx| s.run(Command::Alone, tx)), s.tree.columns() > 1))
            .child(tool("fold", Command::Fold.label(s), &format!("{MOD}."), if s.fold { &icons::FOLD } else { &icons::FULL }, !s.fold, t,
                |s, tx| s.run(Command::Fold, tx)))
            .child(tool("map", "Page map", "", &icons::MAP, s.map.is_some(), t, |s, tx| {
                if s.map.is_some() { s.close_map(tx) } else { s.open_map(map::Scope::Page, tx) }
            }));
    }
    let right = right;
    // The sidebar has its own.
    let right = if side { right } else { right.child(tool("search", "Search", &format!("{MOD}K"), &icons::SEARCH, false, t, |s, tx| s.open_palette(tx))) };
    let right = right
        .child(tool("keys", "Shortcuts", &format!("{MOD}/"), &icons::KEYS, s.keys, t, |s, tx| s.run(Command::Keys, tx)));
    row().key("bar").w_full().h(BAR_H).pr(8.0).window_drag().gap(if side { 8.0 } else { 0.0 }).items_center().child(corner).child(left.motion(theme::MOVE)).child(right)
}

// ---- sidebar ----

/// Notes over days. Each scrolls by itself, so however many there are of one, the other is there.
/// Names are the loudest thing in it, and the page you're on is the loudest name.
fn sidebar(s: &App, t: &Theme, w: f32, h: f32) -> El {
    let now = journal::today();
    let menu = s.menu.as_ref().map(|m| format!("{:?}", m.on));
    let naming = s.naming.as_ref().map(|n| &n.name);
    let version = ((s.listed, s.split, s.by_name, w.to_bits()), t.dark, h.to_bits(), s.turned, s.path(), now.to_string(), menu, naming, s.over.clone());
    rune::memo("sidebar-list", version, || {
        let branches = s.journal.branches();
        // Once it's still, a list that stopped between two rows moves on to the nearer one.
        let list = |n: usize, inner: El, rows: usize| {
            let at = s.lists[n].clone();
            col().key(LISTS[n]).w_full().h(rows as f32 * ROW_H).scroll(ScrollSpec { stick_bottom: false }).scroll_margin(ROW_H).on_scroll_offset(move |p| at.set(p.offset[1]))
                .child(inner.on_layout_tx(|s: &mut App, _, tx| {
                    s.list_moved(tx);
                    tx.live_only();
                }))
        };
        let fit = |room: f32| (room / ROW_H).floor().max(1.0) as usize;
        // Pinned pages come first, and take at most a third of the sidebar. The rest shares what's left.
        let pins = s.pinned();
        let pin_rows = pins.len().min(fit(h * 0.3));
        let pinned_h = if pins.is_empty() { 0.0 } else { 40.0 + pin_rows as f32 * ROW_H + 8.0 };
        let room = h - pinned_h;
        let pinned = if pins.is_empty() { el() } else { pinned_list(s, t, &pins, pin_rows) };
        let (notes, many) = notes(s, t, &branches);
        // As many notes as there are, until the days are down to a few rows, unless the line between
        // them has been dragged. There are always some days.
        let most = fit(room - 40.0 - 40.0 - 9.0 - 48.0 - 3.0 * ROW_H);
        let many = many.min(s.split.unwrap_or(most).clamp(1, most));
        // What's left under the notes, less search, the two bars and the line.
        let left = fit(room - 40.0 - 40.0 - many as f32 * ROW_H - 9.0 - 48.0);
        let add = |key: &str, label: &str, keys: String, i: &'static Icon, f: fn(&mut App, &mut Tx)| press(key, label, t, f).size(28.0, 28.0).help(format!("{label}{keys}")).child(icon(i, 16.0).color(t.muted));
        let home = s.journal.notes_folder();
        let sort_y = BAR_H + 40.0 + pinned_h + 36.0;
        let buttons = row().items_center().gap(2.0)
            .child(press("home", "Home", t, |s, tx| s.run(Command::Home, tx)).size(28.0, 28.0).help("Home")
                .child(icon(&icons::HOUSE, 16.0).color(if s.home { t.ink } else { t.muted })))
            .child(press("sort", "Sort notes", t, move |s, tx| s.open_menu(On::Sort, w - 256.0, sort_y, tx)).size(28.0, 28.0)
                .help(if s.by_name { "Sorted by name" } else { "Sorted by last edited" }).child(icon(&icons::SORT, 16.0).color(t.muted)))
            .child(add("new-folder", "New folder", String::new(), &icons::NEW_FOLDER, |s, tx| s.run(Command::NewFolder, tx)))
            .child(add("new-note", "New note", format!("   {MOD}N"), &icons::PLUS, |s, tx| s.new_note(&s.journal.notes_folder(), tx)));
        let top = section(t, "Notes", buttons);
        let search = row().key("search").role("button").label("Search").w_full().h(32.0).px(8.0).gap(8.0).items_center().radius(4.0).border(1.0, t.line).hover(t.hover).press(t.on).focusable(true)
            .preserve_focus_on_press(true).cursor(Cursor::Text).on_press_tx(|s: &mut App, tx| s.open_palette(tx))
            .child(icon(&icons::SEARCH, 16.0).color(t.muted)).child(text("Search").font(theme::LABEL).color(t.muted).grow(1.0)).child(text(format!("{MOD}K")).font(theme::SMALL).color(t.muted));
        let vault = row().key("vault").role("button").label(format!("Vault: {}", vault_name(&s.journal.folder))).grow(1.0).min_w(0.0).h(32.0).px(8.0).gap(8.0).items_center().radius(4.0).motion(Spring::NONE).hover(t.hover).press(t.on).focusable(true)
            .preserve_focus_on_press(true).cursor(Cursor::Pointer).help(s.journal.folder.display().to_string()).on_press_tx(move |s: &mut App, tx| s.open_menu(On::Vaults, 8.0, BAR_H + h - 48.0, tx))
            .child(icon(&icons::VAULT, 16.0).color(t.muted)).child(text(vault_name(&s.journal.folder)).font(theme::LABEL).color(t.soft).truncate().grow(1.0).min_w(0.0))
            .child(if s.journal.is_encrypted() { icon(&icons::LOCK, 12.0).color(t.muted).help("Encrypted") } else { el() })
            .child(icon(&icons::CHOOSE, 12.0).color(t.muted));
        col().role("navigation").label("Notes and days").w(w).h_full().fill(t.side).border_sides([0.0, 1.0, 0.0, 0.0], t.line)
            .transition(Transition::move_edge(Edge::Leading).fade_last(0.01).springs(theme::MOVES))
            .child(el().w_full().px(8.0).pb(8.0).child(search))
            .child(pinned)
            .child(drop_in(top, home, s, t))
            .child(list(0, notes, many))
            .child(el().key("split").a11y_hidden().w_full().h(9.0).px(16.0).pt(8.0).cursor(Cursor::ResizeNs).child(el().w_full().h(1.0).fill(t.line))
                .on_drag(move |s: &mut App, d, tx| {
                    if d.phase == rune::Phase::Down {
                        d.data = many as f32;
                    }
                    s.set_split(Some((d.data + d.dy / ROW_H).round().clamp(1.0, most as f32) as usize), d.phase == rune::Phase::Up);
                    tx.instant();
                })
                .on_double_press(|s: &mut App| s.set_split(None, true)))
            .child(list(1, days(s, t, &branches), left))
            .child(el().grow(1.0))
            .child(row().w_full().padding(8.0).gap(2.0).items_center().child(vault)
                .child(tool("stats-open", "Statistics", "", &icons::BARS, false, t, |s, tx| s.run(Command::Stats, tx)))
                .child(tool("settings-open", "Settings", &format!("{MOD},"), &icons::SETTINGS, false, t, |s, tx| s.run(Command::Settings, tx))))
    })
}

/// A heading in the sidebar: what the list under it is, and its own buttons.
fn section(t: &Theme, name: &str, right: El) -> El {
    row().w_full().h(40.0).pl(16.0).pr(8.0).items_center().child(text(name.to_owned()).font(theme::GROUP).color(t.muted)).child(el().grow(1.0)).child(right)
}

/// The pages pinned to the top of the sidebar, under a heading of their own. It scrolls once there
/// are more than fit in `rows`.
fn pinned_list(s: &App, t: &Theme, pins: &[Page], rows: usize) -> El {
    let mut list = col().w_full().px(8.0);
    for page in pins {
        let name = s.called(page);
        let open = !s.home && s.page == *page;
        list = list.child(entry(format!("pin-{}", s.journal.id(page)), name.clone(), page.clone(), s, t).child(entry_name(&name, false, open, t)));
    }
    let head = section(t, "Pinned", el());
    let body = col().key("pinned").w_full().h(rows as f32 * ROW_H).scroll(ScrollSpec { stick_bottom: false }).scroll_margin(ROW_H).child(list);
    col().w_full().child(head).child(body).child(el().w_full().h(8.0))
}

/// A note dragged on to this goes in `folder`.
fn drop_in(e: El, folder: std::path::PathBuf, s: &App, t: &Theme) -> El {
    let e = if s.over.as_ref() == Some(&folder) { e.fill(t.on) } else { e };
    let over = folder.clone();
    e.on_payload_hover(move |s: &mut App, hover, _| match hover.phase() {
        rune::PayloadHoverPhase::Leave => s.over = s.over.take().filter(|o| *o != over),
        _ => s.over = Some(over.clone()),
    })
    .on_payload_drop_as(move |s: &mut App, page: &Page, _, _| s.move_note(page.clone(), &folder))
}

fn entry(key: String, label: String, page: Page, s: &App, t: &Theme) -> El {
    let r = row().key(key).role("link").label(label).w_full().h(32.0).px(8.0).gap(8.0).items_center().radius(4.0).motion(Spring::NONE).hover(t.hover).press(t.on).focusable(true).cursor(Cursor::Pointer);
    let on = On::Page(page.clone());
    let r = if !s.home && s.page == page {
        r.fill(t.on)
    } else if s.menu.as_ref().is_some_and(|m| m.on == on) {
        r.fill(t.hover)
    } else {
        r
    };
    let opening = page.clone();
    let r = r.on_press_tx(move |s: &mut App, tx| s.go(page.clone(), tx)).on_secondary_press(move |s: &mut App, at, tx| s.open_menu(on.clone(), at.x, at.y, tx));
    // A second click on a note renames it; the first already opened it.
    if matches!(opening, Page::Note(_)) {
        r.on_double_press_tx(move |s: &mut App, tx| s.rename_note(opening.clone(), tx))
    } else {
        r
    }
}

/// What a page in the list is called.
fn entry_name(name: &str, faint: bool, open: bool, t: &Theme) -> El {
    let color = if faint { t.muted } else if open { t.ink } else { t.soft };
    text(name.to_owned()).font(if open { theme::HERE } else { theme::ROW }).color(color).truncate().grow(1.0).min_w(0.0)
}

/// Folders, then the notes that aren't in one, each with the last one written in first. And how
/// many rows that is. A note made from a page is under that page instead.
fn notes(s: &App, t: &Theme, branches: &Branches) -> (El, usize) {
    let mut all: Vec<_> = s.journal.recent_notes().into_iter().map(|(path, note)| (path.clone(), note.name().to_owned())).collect();
    if s.by_name {
        all.sort_by_cached_key(|n| (search::fold(&n.1), n.0.clone()));
    }
    // One you've just started is there before there's anything in it.
    if let Page::Note(p) = &s.page
        && !s.journal.notes.contains_key(p)
    {
        all.insert(0, (p.clone(), s.name()));
    }
    let nested: HashSet<PathBuf> = branches.values().flatten().cloned().collect();
    let field = |n: &Naming| {
        row().key("naming-row").w_full().h(32.0).px(8.0).gap(8.0).items_center().radius(4.0).fill(t.hover).child(icon(&icons::FOLDER, 16.0).color(t.muted))
            .child(text_input(&n.name, theme::ROW).key(NAMING).label("Folder name").single_line().grow(1.0).min_w(0.0).color(t.ink).caret_color(t.ink).caret_style(caret()).selection_color(t.selection)
                .placeholder("Folder name", t.muted).no_focus_ring().on_edit(|s: &mut App| s.naming())
                .on_focus_change(|s: &mut App, on, _| {
                    if !on {
                        s.named_folder(true);
                    }
                }))
    };
    let (mut list, mut rows) = (col().w_full().px(8.0), 0);
    if all.is_empty() && s.journal.folders.is_empty() && s.naming.is_none() {
        list = list.child(row().key("notes-empty").w_full().h(ROW_H).px(8.0).items_center().child(text("No notes").font(theme::SMALL).color(t.muted).truncate()));
        rows += 1;
    }
    if let Some(n) = s.naming.as_ref().filter(|n| n.folder.is_none()) {
        rows += 1;
        list = list.child(field(n));
    }
    for folder in &s.journal.folders {
        rows += 1;
        if let Some(n) = s.naming.as_ref().filter(|n| n.folder.as_ref() == Some(folder)) {
            list = list.child(field(n));
            continue;
        }
        let (name, closed) = (s.journal.folder_name(folder), s.is_closed(folder));
        let inside: Vec<_> = all.iter().filter(|n| n.0.parent() == Some(folder) && !nested.contains(&n.0)).collect();
        let on = On::Folder(folder.clone());
        let mut r = row().key(format!("folder-{}", folder.display())).role("button").label(name.clone()).expanded(!closed).w_full().h(32.0).px(8.0).gap(8.0).items_center().radius(4.0).motion(Spring::NONE).hover(t.hover).press(t.on).focusable(true).cursor(Cursor::Pointer);
        if s.menu.as_ref().is_some_and(|m| m.on == on) {
            r = r.fill(t.hover);
        }
        let toggle = folder.clone();
        let r = r.on_press(move |s: &mut App| s.set_closed(&toggle, !closed)).on_secondary_press(move |s: &mut App, at, tx| s.open_menu(on.clone(), at.x, at.y, tx))
            .child(icon(if closed { &icons::ON } else { &icons::OPEN }, 16.0).color(t.muted))
            .child(entry_name(&name, false, false, t))
            .child(text(inside.len().to_string()).font(theme::DATE).color(t.muted));
        // The folder and everything shown in it are one place to drop a note on, not just its name.
        let mut group = col().key(format!("folder-group-{}", folder.display())).w_full().radius(4.0).child(r);
        if !closed {
            for (path, name) in inside {
                let mut under = vec![];
                note_rows(s, t, branches, path, name, STEP, &mut under);
                rows += under.len();
                group = under.into_iter().fold(group, |group, row| group.child(row));
            }
        }
        list = list.child(drop_in(group, folder.clone(), s, t));
    }
    // Notes in no folder: dropping one on them takes a note out of its folder.
    let home = s.journal.notes_folder();
    let mut loose = col().key("notes-loose").w_full().radius(4.0);
    for (path, name) in all.iter().filter(|n| n.0.parent() == Some(&home) && !nested.contains(&n.0)) {
        let mut under = vec![];
        note_rows(s, t, branches, path, name, 0.0, &mut under);
        rows += under.len();
        loose = under.into_iter().fold(loose, |loose, row| loose.child(row));
    }
    (list.child(drop_in(loose, home, s, t)), rows)
}

/// A note in the list, then the notes made from it, each a step further in.
fn note_rows(s: &App, t: &Theme, branches: &Branches, path: &Path, name: &str, inset: f32, out: &mut Vec<El>) {
    out.push(note_entry(path, name, inset, s, t));
    if inset >= MOST_STEPS {
        return;
    }
    for child in ordered(s, branches.get(&Page::Note(path.to_owned()))) {
        let name = s.journal.notes.get(child).map_or(journal::UNTITLED, |n| n.name());
        note_rows(s, t, branches, child, name, inset + STEP, out);
    }
}

/// The notes made from a page, in the order the sidebar is sorted by.
fn ordered<'a>(s: &App, notes: Option<&'a Vec<PathBuf>>) -> Vec<&'a PathBuf> {
    let mut notes: Vec<&PathBuf> = notes.into_iter().flatten().collect();
    let note = |p: &PathBuf| s.journal.notes.get(p);
    if s.by_name {
        notes.sort_by_cached_key(|p| (search::fold(note(p).map_or(journal::UNTITLED, |n| n.name())), (*p).clone()));
    } else {
        notes.sort_by_key(|p| std::cmp::Reverse(note(p).map(|n| n.changed)));
    }
    notes
}

fn note_entry(path: &Path, name: &str, inset: f32, s: &App, t: &Theme) -> El {
    let page = Page::Note(path.to_owned());
    let shown = entry_name(name, name == journal::UNTITLED, !s.home && s.page == page, t);
    entry(format!("note-{}", path.display()), name.to_owned(), page.clone(), s, t).pl(8.0 + inset).drag_payload(page).drag_preview_label(name.to_owned()).child(shown)
}

fn days(s: &App, t: &Theme, branches: &Branches) -> El {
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
    let mut list = col().w_full().px(8.0);
    for month in dates.chunk_by(|a, b| (a.year(), a.month()) == (b.year(), b.month())) {
        let form = if month[0].year() == now.year() { "%B" } else { "%B %Y" };
        // It stays at the top while its days scroll under it.
        let name = row().w_full().h(ROW_H).px(8.0).pt(6.0).items_center().fill(t.side).sticky_top(0.0)
            .child(text(month[0].strftime(form).to_string()).font(theme::GROUP).color(t.muted));
        let mut group = col().w_full().child(name);
        for &d in month {
            let is_open = !s.home && open == Some(d);
            // Just the date: the month is the heading above it. A day with nothing in it is faint.
            let name = if d == now { format!("Today, {}", d.strftime("%A %-d")) } else { d.strftime("%A %-d").to_string() };
            let written = s.journal.days.contains_key(&d);
            group = group.child(entry(format!("day-{d}"), journal::long(d), Page::Day(d), s, t)
                .child(entry_name(&name, !written, is_open, t)));
            // Notes made from this day sit under it.
            let mut under = vec![];
            for child in ordered(s, branches.get(&Page::Day(d))) {
                let name = s.journal.notes.get(child).map_or(journal::UNTITLED, |n| n.name());
                note_rows(s, t, branches, child, name, STEP, &mut under);
            }
            for row in under {
                group = group.child(row);
            }
        }
        list = list.child(group);
    }
    list
}

/// A menu in the sidebar. It opens from the pointer, and up when there's no room below.
fn menu(s: &App, t: &Theme, w: f32, h: f32) -> Option<El> {
    let m = s.menu.as_ref()?;
    const WIDE: f32 = 248.0;
    let apart = |n: usize| n > 0 && m.items[n].is_apart();
    let lines = (0..m.items.len()).filter(|&n| apart(n)).count();
    let tall = (10.0 + 32.0 * m.items.len() as f32 + 9.0 * lines as f32).min(h - 16.0);
    let up = m.y + tall + 8.0 > h;
    let name = match &m.on {
        On::Page(page) => s.called(page),
        On::Folder(folder) => s.journal.folder_name(folder),
        On::Vaults => "Vaults".into(),
        On::Sort => "Sort notes".into(),
        On::Writing => s.name(),
    };
    let mut list = col().w_full().padding(4.0);
    for (n, item) in m.items.iter().enumerate() {
        let (key, face) = match item {
            Item::NewNote => ("new".into(), &icons::PLUS),
            Item::Rename => ("rename".into(), &icons::RENAME),
            Item::Copy => ("copy".into(), &icons::COPY),
            Item::History => ("history".into(), &icons::HISTORY),
            Item::Move => ("move".into(), &icons::FOLDER),
            Item::To(folder) if *folder == s.journal.notes_folder() => ("to-none".into(), &icons::NOTE),
            Item::To(folder) => (format!("to-{}", s.journal.folder_name(folder)), &icons::FOLDER),
            Item::NewFolder => ("new-folder".into(), &icons::NEW_FOLDER),
            Item::Reveal => ("reveal".into(), if matches!(m.on, On::Page(_) | On::Writing) { &icons::NOTE } else { &icons::FOLDER }),
            Item::Pin => ("pin".into(), &icons::PIN),
            Item::Print => ("print".into(), &icons::PRINT),
            Item::ExportPdf => ("export-pdf".into(), &icons::EXPORT),
            Item::ExportHtml => ("export-html".into(), &icons::EXPORT),
            Item::ByName(true) => ("by-name".into(), &icons::NAME),
            Item::ByName(false) => ("by-date".into(), &icons::HISTORY),
            Item::Delete => ("delete".into(), &icons::TRASH),
            Item::Vault(folder) => (format!("vault-{}", vault_name(folder)), &icons::VAULT),
            Item::OpenVault => ("open-vault".into(), &icons::PLUS),
            Item::Forget => ("forget".into(), &icons::CLOSE),
        };
        if apart(n) {
            list = list.child(el().a11y_hidden().w_full().h(1.0).my(4.0).fill(t.line));
        }
        let (label, pick) = (item.label(s), item.clone());
        let mut r = row().key(format!("menu-{key}")).role("menuitem").label(label.clone()).w_full().h(32.0).px(8.0).gap(10.0).items_center().radius(4.0).motion(Spring::NONE).press(t.on).cursor(Cursor::Pointer)
            .on_hover(move |s: &mut App| {
                if let Some(m) = &mut s.menu {
                    m.at = Some(n);
                }
            })
            .on_press_tx(move |s: &mut App, tx| s.pick_item(pick.clone(), tx))
            .child(icon(face, 16.0).color(t.muted)).child(text(label).font(theme::LABEL).color(t.ink).truncate().grow(1.0).min_w(0.0));
        if matches!(item, Item::Vault(v) if *v == s.journal.folder) || *item == Item::ByName(s.by_name) {
            r = r.child(icon(&icons::CHECK, 16.0).color(t.ink));
        }
        list = list.child(if m.at == Some(n) { r.fill(t.on) } else { r });
    }
    Some(floating(t).key("menu").role("menu").label(name).w(WIDE).max_h(h - 16.0).absolute(m.x.min(w - WIDE - 8.0).max(8.0), if up { (m.y - tall).max(8.0) } else { m.y })
        .transition(Transition::scale_anchor(0.96, rune::Vec2::new(0.0, if up { 1.0 } else { 0.0 })).springs(theme::FADE))
        .modal_tx(true, |s: &mut App, tx| s.close_menu(tx)).modal_secondary_repost(true)
        .child(col().w_full().min_h(0.0).shrink().scroll(ScrollSpec { stick_bottom: false }).child(list)))
}

// ---- page ----

/// `w` is the room for writing. The gutter comes after it.
/// Nothing open: the day in small letters and Whorl in large, with the things to do about it --
/// actions to press and the notes last written in -- centred in the room the page would take.
fn home(s: &App, t: &Theme, w: f32, h: f32) -> El {
    let actions = col().key("home-actions").w_full().gap(2.0)
        .child(action("home-today", "Today", &format!("{MOD}T"), t, |s, tx| s.run(Command::Today, tx)))
        .child(action("home-new", "New note", &format!("{MOD}N"), t, |s, tx| s.run(Command::New, tx)))
        .child(action("home-search", "Search", &format!("{MOD}K"), t, |s, tx| s.open_palette(tx)));
    let mut recent: Vec<El> = vec![];
    for (path, note) in s.journal.recent_notes().into_iter().take(3) {
        let page = Page::Note(path.clone());
        let label = note.name().to_owned();
        recent.push(
            press(format!("home-recent-{}", path.display()), &label, t, move |s, tx| s.go(page.clone(), tx)).w_full().h(32.0).items_center()
                .child(text(label).font(theme::LABEL).color(t.ink).truncate().grow(1.0).min_w(0.0)),
        );
    }
    let mut content = col().key("home-column").w((w - 48.0).min(440.0)).gap(6.0).items_center()
        .child(text(journal::long(journal::today()).to_uppercase()).font(theme::HEAD).color(t.muted))
        .child(text("Whorl").font(theme::HEADING).color(t.ink))
        .child(el().h(6.0))
        .child(text("START").font(theme::HEAD).color(t.muted).w_full())
        .child(actions);
    if !recent.is_empty() {
        let mut list = col().key("home-recent").w_full().gap(4.0);
        for row in recent {
            list = list.child(row);
        }
        content = content.child(el().h(6.0)).child(text("RECENT").font(theme::HEAD).color(t.muted).w_full()).child(list);
    }
    col().key("home-view").w(w).h(h).fill(t.page).transition(Transition::opacity().springs(theme::FADE))
        .child(col().key("home-scroll").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false })
            .child(col().w_full().min_h(h).px(24.0).py(24.0).center().child(content)))
}

fn page(s: &App, cx: &mut Cx<App>, t: &Theme, w: f32, h: f32) -> El {
    let tree = s.shown();
    let columns = tree.columns();
    let widths = Widths::of(w, columns);
    s.still.set(cx.is_reduced_motion());
    s.caret.set(s.me.and_then(|me| cx.caret(&field_key(me))).map(|c| c[0]));
    let order = tree.order();
    // On a long page only the blocks near what's visible are drawn (see `mounted` below); every
    // block still needs a height for laying out, from the screen if it's drawn, from the last
    // time it was if it isn't, or an estimate if it never has been.
    let full: layout::IdMap<f32> = {
        let mut cache = s.heights.borrow_mut();
        let drawn = s.drawn.borrow();
        order
            .iter()
            .map(|&id| {
                let para = tree.is_paragraph(id);
                let fw = (if para { widths.entry } else { widths.thought }) - 2.0 * SIDE;
                let body = &tree[id].body;
                let cached = cache.get(&id).filter(|(wb, len, _)| *wb == fw.to_bits() && *len == body.text.len()).map(|e| e.2);
                // Only a block drawn last time has a size in the layout to read.
                let measured = drawn.contains_key(&id).then(|| cx.layout_size(&field_key(id))).flatten();
                let field_h = match measured {
                    Some(z) => {
                        cache.insert(id, (fw.to_bits(), body.text.len(), z[1]));
                        z[1]
                    }
                    None => cached.unwrap_or_else(|| estimate_height(body, fw, para)),
                };
                (id, 2.0 * pad(para) + field_h)
            })
            .collect()
    };
    let folded = layout::rest(&tree, &|id| full[&id]);
    let (places, [wide, tall]) = layout::lay(&tree, widths, &|id| if s.is_open(id) { full[&id] } else { folded[&id] });
    // A long title pushes the writing down.
    let top = TOP + if matches!(s.page, Page::Note(_)) { cx.layout_size(TITLE).map_or(0.0, |z| (z[1] - theme::HEADING_LINE).max(0.0)) } else { 0.0 };
    let notes = Notes::of(order.iter().map(|&id| &tree[id].body));
    // Sorted, so checking membership is a binary search rather than a scan of the whole chain.
    let mut lit: Vec<Id> = match s.me.filter(|&me| tree.has(me)) {
        Some(me) => tree.chain(me).into_iter().chain(tree.under(me)).collect(),
        None => vec![],
    };
    lit.sort_unstable();
    lit.dedup();
    // What every block's field needs to know about the page as a whole, worked out once here
    // rather than once per block.
    let find_marks: HashMap<Id, Vec<(std::ops::Range<usize>, bool)>> = match &s.find {
        Some(f) => f.hits.iter().enumerate().fold(HashMap::new(), |mut m, (i, (id, r))| {
            m.entry(*id).or_default().push((r.clone(), f.at == Some(i)));
            m
        }),
        None => HashMap::new(),
    };
    let page_blank = s.tree.is_blank();
    let today = journal::today();
    let left = layout::left(w, columns);
    s.seen.set((w, s.seen.get().1));
    *s.tops.borrow_mut() = tree.paragraphs().iter().map(|id| (*id, top + places[id].y + places[id].h + places[id].slide)).collect();
    // When the last column goes while it's in view, its room stays until the page has slid back.
    let full_w = w.max(left + wide + layout::edge(w));
    let sheet_w = full_w.max(if s.is_sliding() { s.seen.get().1 + w } else { 0.0 });
    let h = if full_w > w { h - GUTTER } else { h };
    let backs = s.linking();
    // A footnote's notes sit at the foot of the entry, and what links here under them.
    let notes_h = if notes.list.is_empty() { 0.0 } else { FOOT_TOP + notes.list.iter().map(|n| FOOT_NOTE + n.source.lines().count() as f32 * 20.0).sum::<f32>() };
    let foot = notes_h + if backs.is_empty() { 0.0 } else { FOOT_GAP + backlinks_height(backs.len()) };
    let sheet_h = (top + tall + foot + h * 0.4).max(h);
    let mut sheet = el().key("sheet").w(sheet_w).h(sheet_h).on_press_tx(|s: &mut App, tx| s.let_go(tx));

    // ---- head ----
    if s.noise.is_none() {
        s.title.set(s.name());
    }
    let day = match s.page {
        Page::Day(d) => journal::long(d),
        Page::Note(_) => "Note".into(),
        Page::File(_) => "File".into(),
    };
    // It stays put when the page slides along.
    let head_w = if columns == 1 { widths.entry } else { w - left - layout::edge(w) } - 2.0 * SIDE;
    let note = matches!(s.page, Page::Note(_));
    let head = col().key("head").absolute(left + SIDE, 44.0).w(head_w).gap(10.0).motion(theme::MOVE);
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
    let deep = |id: &Id| tree.depth(*id) + 1 == columns;
    let opens = Some(order.iter().copied().filter(deep).collect::<Vec<_>>()).filter(|d| d.len() == 1 && columns > 1).map(|d| {
        let was = Widths::of(w, columns - 1);
        let end = layout::left(w, columns - 1) + was.entry + (columns - 2) as f32 * (GAP_X + was.thought);
        (d[0], (end + GAP_X - left - places[&d[0]].x).max(0.0))
    });
    let arrive = |id: Id, from: Transition| match opens {
        // Where nothing else makes room for it, the page slides along and brings it in.
        Some((new, by)) if new == id && !s.whole => Transition::asymmetric(Transition::offset(by, 0.0).combined(Transition::opacity()), Transition::opacity()).springs(rune::SpringPair::new(theme::MOVE, theme::FADE.exit)),
        _ => enter(from),
    };

    // ---- lines ----
    // A long page draws only the blocks near the viewport: building and laying out thousands of
    // fields a commit is what made typing on one lag, and the rest are off-screen anyway. The
    // caret's block, the picker's and find's current match always draw, wherever they are.
    const VIRTUAL_MIN: usize = 200;
    const VIRTUAL_MARGIN: f32 = 1200.0;
    let link_id = s.link.as_ref().map(|pick| pick.id);
    let find_id = s.find.as_ref().and_then(|f| f.at.and_then(|i| f.hits.get(i)).map(|h| h.0));
    let scroll = s.scroll.get();
    let across_at = s.seen.get().1;
    s.built_at.set((scroll, across_at));
    let mounted = |id: Id| -> bool {
        if order.len() <= VIRTUAL_MIN || s.me == Some(id) || link_id == Some(id) || find_id == Some(id) {
            return true;
        }
        let p = places[&id];
        let (y0, y1) = (top + p.y, top + p.y + p.h + p.slide);
        if y1 < scroll - VIRTUAL_MARGIN || y0 > scroll + h + VIRTUAL_MARGIN {
            return false;
        }
        let (x0, x1) = (left + p.x, left + p.x + p.w);
        x1 > across_at - VIRTUAL_MARGIN && x0 < across_at + w + VIRTUAL_MARGIN
    };
    // Lit ones last, so they're never crossed by a plain one.
    for bright in [false, true] {
        for &id in &order {
            let p = places[&id];
            let (x, from) = (left + p.x + p.w + RAIL, top + p.mid());
            for &k in &tree[id].kids {
                if !mounted(k) || (lit_has(&lit, &id) && lit_has(&lit, &k)) != bright {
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
    let mut now_drawn: layout::IdMap<()> = layout::IdMap::default();
    for (n, &id) in order.iter().enumerate() {
        if !mounted(id) {
            continue;
        }
        now_drawn.insert(id, ());
        let p = places[&id];
        let focus = Focus { lit: &lit, notes: &notes, blank: page_blank, today, marks: &find_marks };
        let mut b = block(s, &tree, t, id, p.w, (!s.is_open(id)).then_some((p.h, p.h < full[&id])), focus);
        // One too tall for the window has to scroll, or its end could never be read.
        if p.slide > 0.0 && p.h + 2.0 * HOLD < h {
            b = b.sticky_top(HOLD);
        }
        // The first thought comes out of what it came from, and any other from the one before it.
        let first = !tree.is_paragraph(id) && tree.before(id).is_none();
        let from = if first { Transition::offset(-12.0, 0.0) } else { Transition::offset(0.0, -12.0) };
        sheet = sheet.child(el().key(format!("at-{id}")).absolute(left + p.x, top + p.y).size(p.w, p.h + p.slide).items_start().motion(theme::MOVE).paint_order((order.len() - n).min(i16::MAX as usize) as i16)
            .transition(arrive(id, from.combined(Transition::opacity())))
            .child(b));
    }
    if let Some(hint) = hint(s, t, w, &places, left, top) {
        sheet = sheet.child(hint);
    }
    // The picker `[[` opens sits just under the thought it's in.
    if let Some(pick) = &s.link
        && let Some(p) = places.get(&pick.id)
    {
        let pw = p.w.clamp(200.0, 340.0);
        let mut list = col().w_full().padding(4.0);
        for (n, offer) in pick.offers.iter().enumerate() {
            let face = match &offer.go {
                Go::Link(name) if name.parse::<Date>().is_ok() => &icons::DAY,
                _ => &icons::NOTE,
            };
            let label = offer.label.clone();
            let mut r = row().key(format!("link-{n}")).role("option").label(label.clone()).w_full().h(32.0).px(8.0).gap(8.0).items_center().radius(4.0)
                .motion(Spring::NONE).cursor(Cursor::Pointer)
                .on_hover(move |s: &mut App| s.link_hover(n))
                .on_press_tx(move |s: &mut App, tx| {
                    s.link_hover(n);
                    s.link_take(tx);
                })
                .child(icon(face, 14.0).color(t.muted))
                .child(text(label).font(theme::LABEL).color(t.ink).truncate().grow(1.0).min_w(0.0));
            if n == pick.picked {
                r = r.fill(t.on);
            }
            list = list.child(r);
        }
        let picker = floating(t).key("link-pick").role("listbox").label("Link to a page").w(pw)
            .absolute(left + p.x, top + p.y + p.h + 6.0).paint_order(i16::MAX - 4)
            .transition(Transition::opacity().springs(theme::FADE))
            .child(list);
        sheet = sheet.child(picker);
    }
    let foot_at = top + tall + notes_h;
    if !notes.list.is_empty() {
        sheet = sheet.child(foot_notes(t, &notes, widths.entry).absolute(left, top + tall + FOOT_TOP));
    }
    if !backs.is_empty() {
        sheet = sheet.child(backlinks(s, t, &backs, widths.entry, left, foot_at + FOOT_GAP));
    }

    *s.drawn.borrow_mut() = now_drawn;
    let mut spot = el().key("spot").a11y_hidden().inert().absolute(0.0, 0.0).size(1.0, sheet_h);
    for &id in &order {
        // The spots are scroll targets for focusing a block, which draws it (it's then the
        // caret's, or find's current match), so an undrawn block needs no spot either.
        if !mounted(id) {
            continue;
        }
        let p = places[&id];
        let here = el().key(here_key(id)).size(1.0, p.h);
        let here = if p.slide > 0.0 && p.h + 2.0 * HOLD < h { here.sticky_top(HOLD) } else { here };
        spot = spot.child(el().key(format!("spot-{id}")).motion(theme::MOVE).absolute(0.0, top + p.y).size(1.0, p.h + p.slide).items_start().child(here));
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
    let (named, lift) = (s.named.clone(), s.lift.clone());
    let view = el().key(format!("view-{}", s.turned)).absolute(0.0, 0.0).w_full().h(h).clip_fade(0.0, 0.0, 0.0, if full_w > w { 24.0 } else { 0.0 }).transition(turn).transition_motion(theme::MOVE, Spring::new(0.1, 0.0)).child(
        el().key("page").w_full().h_full().scroll(ScrollSpec { stick_bottom: false }).scroll_margin(48.0)
            .on_secondary_press(|s: &mut App, at, tx| s.open_menu(On::Writing, at.x, at.y, tx))
            .on_scroll_offset(move |at| {
                if at.offset[1] != scroll.replace(at.offset[1]) {
                    bars.pulse(1.0, 0.0, LINGER);
                }
                named.set(if at.offset[1] > GONE { 1.0 } else { 0.0 });
                lift.set([0.0, -at.offset[1]]);
                thumb.set([0.0, at.offset[1] / at.max[1].max(1.0) * (room - bar_h)]);
            })
            .child(head.paint_order(i16::from(note)))
            .child(spot)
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
    if full_w > w {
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

/// Between the entry and what links to the page.
const FOOT_GAP: f32 = 48.0;
const BACKS_SHOWN: usize = 8;
const BACK_ROW: f32 = 52.0;

fn backlinks_height(n: usize) -> f32 {
    let more = if n > BACKS_SHOWN { 28.0 } else { 0.0 };
    36.0 + n.min(BACKS_SHOWN) as f32 * BACK_ROW + more
}

/// What links to this page, under its entry: each page that names it, and the line it's named in.
fn backlinks(s: &App, t: &Theme, backs: &[Backlink], w: f32, x: f32, y: f32) -> El {
    let mut list = col().key("backlinks").role("list").label("Linked from").absolute(x, y).w(w)
        .child(el().w_full().h(1.0).mb(12.0).fill(t.line))
        .child(text("LINKED FROM").font(theme::HEAD).color(t.muted).pb(4.0).inert());
    for (n, b) in backs.iter().take(BACKS_SHOWN).enumerate() {
        let page = b.page.clone();
        list = list.child(col().key(format!("backlink-{n}")).role("link").label(b.name.clone()).w_full().px(8.0).py(6.0).radius(4.0).hover(t.hover).press(t.on).focusable(true)
            .cursor(Cursor::Pointer).on_press_tx(move |s: &mut App, tx| s.go(page.clone(), tx))
            .child(text(b.name.clone()).font(theme::LABEL).color(if s.page == b.page { t.ink } else { t.soft }).truncate())
            .child(text(format::unlinked(&b.line)).font(theme::SMALL).color(t.muted).truncate()));
    }
    if backs.len() > BACKS_SHOWN {
        list = list.child(text(format!("and {} more", backs.len() - BACKS_SHOWN)).font(theme::SMALL).color(t.muted).px(8.0).py(6.0));
    }
    list
}

/// The field of dots behind the name of the day, from the very top of the window, so nothing
/// divides the bar from the page. Where shaders can't run it's just the page.
fn dots(s: &App, t: &Theme, w: f32) -> El {
    let shader = rune::ElementShader::new(include_str!("dots.wgsl")).uniforms(rune::ShaderUniforms::new().color(t.page).color(t.speck).color(t.ink).live_vec2(&s.pointer));
    el().key("dots").a11y_hidden().inert().absolute(0.0, 0.0).size(w, FIELD).fill(t.page).shader(shader).live_offset(&s.lift)
}

/// What a block is drawn with besides itself: the thoughts that are lit (sorted), and the entry's footnotes.
#[derive(Clone, Copy)]
struct Focus<'a> {
    lit: &'a [Id],
    notes: &'a Notes,
    /// Whether the whole page is blank, and today: worked out once, not once per block.
    blank: bool,
    today: Date,
    /// The find matches in each block, if find is open.
    marks: &'a HashMap<Id, Vec<(std::ops::Range<usize>, bool)>>,
}

fn lit_has(lit: &[Id], id: &Id) -> bool {
    lit.binary_search(id).is_ok()
}

/// One block of writing: a paragraph of the entry, or a thought.
/// A paragraph only has a box round it once it has led to something, so plain writing reads like
/// any other page. `folded` is how tall to make
/// a thought that isn't open, and whether that cuts it short.
fn block(s: &App, tree: &Tree, t: &Theme, id: Id, w: f32, folded: Option<(f32, bool)>, focus: Focus) -> El {
    let Focus { lit, notes, blank, today, marks } = focus;
    let node = &tree[id];
    let paragraph = node.parent == ROOT;
    let here = s.me == Some(id);
    let is_lit = lit_has(lit, &id);
    let pad = pad(paragraph);
    // While you're in a thought, what it has nothing to do with steps back.
    let in_thought = s.me.is_some_and(|me| tree.has(me) && !tree.is_paragraph(me));
    // Thoughts beside it came from the same place, so they stay.
    let parallel = s.me.is_some_and(|me| tree.has(me) && tree[me].parent == node.parent && !paragraph);
    let shown = if is_lit || parallel || !in_thought { 1.0 } else { 0.4 };
    let words = field(s, t, id, w - 2.0 * SIDE, notes, blank, today, marks).opacity(shown).opacity_motion(theme::MOVE);
    let mut words = col().key("words").w(w).px(SIDE).py(pad).child(words);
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
    let boxed = !paragraph || !node.kids.is_empty();
    let ring = if boxed { ring } else { t.ink.alpha(0.0) };
    let mut b = col().key(block_key(id)).w(w).radius(4.0).border(if here && boxed { 2.0 } else { 1.0 }, ring).child(words);
    if !paragraph {
        b = b.fill(t.block);
    }
    if folded.is_some() {
        b = b.role("button").label(node.first_line().to_owned()).focusable(true).cursor(Cursor::Text).hover(t.hover).on_press_tx(move |s: &mut App, tx| s.press(id, tx));
    }
    if !node.kids.is_empty() {
        let color = if is_lit && node.kids.iter().any(|k| lit_has(lit, k)) { t.ink } else { t.wire };
        b = b.child(el().a11y_hidden().inert().absolute(w, MID - WIRE / 2.0).size(RAIL + WIRE / 2.0, WIRE).fill(color));
    }
    if here && s.hands && !(node.is_blank() && node.kids.is_empty()) {
        // Each one sits where the new block will go.
        let dot = |key: &str, label: &str, keys: &str, i: &'static Icon, f: fn(&mut App, Id, &mut Tx)| {
            press(format!("{key}-{id}"), label, t, move |s, tx| f(s, id, tx)).size(20.0, 20.0).radius(10.0).fill(t.raised).border(1.0, t.wire).hover_border(t.ink)
                .tab_index(-1).press_scale(0.88).transition(Transition::scale(0.7).allow_small_scale().springs(theme::FADE)).enter_delay(0.16).help(format!("{label}   {keys}")).paint_order(3).child(icon(i, 12.0).color(t.ink))
        };
        b = b.child(dot("led", "New thought", "Tab", &icons::PLUS, App::led_to).pin(None, Some(MID - 10.0), Some(-10.0), None));
        if !paragraph {
            b = b.child(dot("beside", "New below", &format!("{MOD}Enter"), &icons::PLUS, App::beside).pin(Some(16.0), None, None, Some(-10.0)))
                .child(dot("delete", "Delete", &format!("{MOD}Shift Backspace"), &icons::TRASH, App::delete).pin(None, None, Some(16.0), Some(-10.0)));
        }
    }
    b
}

/// A picture in place of its block: its file and how big it is, or that there's no file.
#[derive(Clone, Hash, PartialEq)]
enum Shown {
    Found(PathBuf, [u32; 2]),
    Missing(String),
}

impl Shown {
    /// How tall it is in a block `w` wide: its own proportions, within the limits.
    fn height(&self, w: f32) -> f32 {
        match self {
            Shown::Found(_, [pw, ph]) => (w * *ph as f32 / (*pw).max(1) as f32).clamp(PICTURE_MIN, PICTURE_MAX),
            Shown::Missing(_) => PICTURE_MISSING,
        }
    }
}

/// What a block that's only a picture shows, or nothing for any other block.
fn shown(s: &App, body: &TextEdit) -> Option<Shown> {
    let (_, src) = format::picture(body.text.trim())?;
    Some(match s.picture_file(src) {
        Some(file) => {
            // A kind of picture that has no header read is shown as if it were a little wider than tall.
            let size = s.picture_size(&file).unwrap_or([4, 3]);
            Shown::Found(file, size)
        }
        None => Shown::Missing(src.replace("%20", " ")),
    })
}

/// A picture, scaled to fit its block, or the line that says it's missing.
fn picture_el(s: &App, t: &Theme, id: Id, shown: &Shown, h: f32) -> El {
    match shown {
        Shown::Found(file, _) => {
            // In a browser the file is in the vault in memory, not at a path the cache can fetch.
            #[cfg(target_arch = "wasm32")]
            let pixels = match crate::vfs::read(file) {
                Ok(bytes) => s.pictures.load_scaled(bytes, PICTURE_PT, 2.0).pixels().clone(),
                Err(_) => s.pictures.file_scaled(file, PICTURE_PT, 2.0).pixels().clone(),
            };
            #[cfg(not(target_arch = "wasm32"))]
            let pixels = s.pictures.file_scaled(file, PICTURE_PT, 2.0).pixels().clone();
            el().key(format!("picture-{id}")).label("Picture").w_full().h(h).radius(4.0).fill(t.hover).pixels_fit(&pixels, SurfaceFit::Fit)
                .on_press_tx(move |s: &mut App, tx| s.focus(id, None, tx))
        }
        Shown::Missing(src) => row().key(format!("picture-{id}")).label("Picture not found").w_full().h(h).px(SIDE).items_center().radius(4.0).border(1.0, t.line)
            .child(text(format!("Picture not found: {src}")).font(theme::SMALL).color(t.muted).truncate().min_w(0.0)),
    }
}

fn field(s: &App, t: &Theme, id: Id, w: f32, notes: &Notes, blank: bool, today: Date, marks_by_id: &HashMap<Id, Vec<(std::ops::Range<usize>, bool)>>) -> El {
    let node = &s.tree[id];
    // Away from the caret, a table, maths or a footnote is drawn as it reads.
    if s.me != Some(id) && format::is_rich(&node.body) {
        return drawn(t, id, w, &node.body, notes);
    }
    let paragraph = node.parent == ROOT;
    let hint = match (paragraph, blank, &s.page) {
        (false, ..) => "A thought",
        (true, true, Page::Day(d)) if *d == today => "What happened today?",
        (true, true, Page::Day(_)) => "What happened?",
        (true, true, _) => "Start writing",
        (true, false, Page::Day(_)) => "And then…",
        _ => "",
    };
    let marks: &[(std::ops::Range<usize>, bool)] = marks_by_id.get(&id).map_or(&[], Vec::as_slice);
    let picture = shown(s, &node.body);
    // A `[[wikilink]]` reads as its words, underlined: the brackets are hidden and the words kept.
    // The one being typed with the picker is the exception: its brackets show until it's taken.
    let composing = s.link.as_ref().is_some_and(|pick| pick.id == id);
    let links = if composing { vec![] } else { format::wiki_spans(&node.body.text) };
    let mut hidden: Vec<std::ops::Range<usize>> = vec![];
    for r in &links {
        hidden.extend([r.start..r.start + 2, r.end - 2..r.end]);
    }
    rune::memo(field_key(id), (&node.body, t.dark, w.to_bits(), hint, s.spelling, &marks, &picture, composing), || {
        let body = &node.body;
        // A ticked box's words are struck through and muted, and a highlight is painted behind its words.
        let (mut struck, mut muted) = (vec![], vec![]);
        for (pill, pid) in body.pills() {
            let end = body.line_range(body.line_of_byte(pill.start)).end;
            // From the first word after the box, so the line through it starts at the words.
            let rest = &body.text[pill.end..end];
            let start = pill.end + (rest.len() - rest.trim_start().len());
            if task::done(pid) == Some(true) && start < end {
                struck.push((start, end, None));
                muted.push(Span { start: start as u32, end: end as u32, color: Some(t.muted), ..Span::default() });
            }
        }
        // What the find bar is looking for is lit, and the current match a little more.
        let mut spans = muted;
        spans.extend(marks.iter().map(|(r, current)| Span::new(r.start, r.end).bg(t.ink.alpha(if *current { 0.42 } else { 0.14 }), 2.0)));
        // A link's words are underlined, which is what says they're a link now the brackets are gone.
        spans.extend(links.iter().map(|r| Span::new(r.start + 2, r.end - 2).underline(t.ink.alpha(0.45))));
        let highlights: Vec<TextHighlight> = body.marks().iter().filter(|m| format::is_highlight(&m.mark)).map(|m| TextHighlight::new(m.range(), t.highlight).radius(3.0)).collect();
        let (ink, quiet) = (t.ink, t.muted);
        let input = text_input(body, if paragraph { theme::TEXT } else { theme::NOTE }).key(field_key(id)).label(if paragraph { "Entry" } else { "Thought" }).w(w).color(t.ink)
            .rich_style(RichStyle { code_fg: None, code_bg: t.ink.alpha(0.08), code_block_bg: t.ink.alpha(0.06), link: t.ink, quote_bar: t.wire, marker: Some(t.muted) })
            .caret_color(t.ink).caret_style(caret()).selection_color(t.selection).placeholder(hint, t.muted).return_inserts_newline(true).spellcheck(s.spelling).no_focus_ring()
            .pill_style(move |pid| box_style(pid, ink, quiet)).on_pill_press(move |s: &mut App, pid: &str, _, tx| {
                s.tick(id, pid, tx);
                true
            })
            .strikes(struck).spans(spans).text_highlights(highlights)
            .on_edit(edit_access(move |s: &mut App| s.field(id)))
            .on_input_key(move |s: &mut App, ev, tx| s.key(id, ev, tx))
            .on_input_change(move |s: &mut App, tx| s.typed(id, tx))
            .on_input_selection(|s: &mut App, _| s.caret_moved())
            .on_input_paste(move |s: &mut App, content, tx| s.paste(id, content, tx))
            .on_focus_change(move |s: &mut App, on, tx| {
                if on {
                    s.entered(id, tx);
                }
            })
            .on_input_press(move |s: &mut App, press, tx| {
                let Some(at) = press.glyph_offset().filter(|_| press.mods().cmd) else { return false };
                let Some(found) = s.tree[id].body.marks().iter().find(|m| m.range().contains(&at) && m.mark.link_url().is_some()).cloned() else { return false };
                if found.mark.link_url() == Some(format::WIKI) {
                    let r = found.range();
                    let title = s.tree[id].body.text[r.start + 2..r.end - 2].to_owned();
                    s.open_name(&title, tx);
                    return true;
                }
                found.mark.link_url().is_some_and(|url| tx.open_url(url).is_ok())
            });
        // A picture's link is hidden, and the picture drawn in its place, below the line.
        let input = match &picture {
            Some(p) => input.conceal(std::iter::once(0..body.text.len())).line_widget(0, p.height(w), picture_el(s, t, id, p, p.height(w))),
            // A picture hides its whole line, and a link only its brackets.
            None if !hidden.is_empty() => input.conceal(hidden.clone()),
            None => input,
        };
        // Space between the paragraphs of one block, which the text itself doesn't hold.
        let parts = body.paragraphs();
        let rows = format::table_rows(&parts, &body.text);
        parts.windows(2).enumerate().fold(input, |input, (k, pair)| {
            // A table's rows sit together, and the table has space above and below it.
            let together = if rows[k] || rows[k + 1] {
                rows[k] && rows[k + 1]
            } else {
                pair[1].soft_break || (pair[0].block.is_list() && pair[1].block.is_list()) || (pair[0].block == pair[1].block && pair[0].block != Block::Paragraph)
            };
            // A list sits close under the line that introduces it.
            let gap = if pair[0].block == Block::Paragraph && pair[1].block.is_list() { 4.0 } else { 10.0 };
            if together { input } else { input.line_widget(pair[0].range.end, gap, el().inert()) }
        })
    })
}

/// A box is its box, in the ink of the words, with no chip round it. A ticked one is quieter,
/// since its words are struck through too.
fn box_style(pill: &str, ink: Color, muted: Color) -> PillStyle {
    let style = PillStyle::new().bg(Color::TRANSPARENT).radius(0.0).pad_x(0.0).margin_x(0.0);
    match task::done(pill) {
        Some(true) => style.fg(muted),
        Some(false) => style.fg(ink),
        None => style,
    }
}

/// A block as the page draws it, while the caret is somewhere else. Maths is drawn once it's
/// ready, which is why its version is in the key. The Markdown it's drawn from is worked out
/// inside the memo, so a commit that changes nothing doesn't write the block out again just to
/// find the memo still holds.
fn drawn(t: &Theme, id: Id, w: f32, body: &TextEdit, notes: &Notes) -> El {
    let key = field_key(id);
    let version = rune_kit::math::version(&key);
    let md = rune::memo(format!("drawn-{key}"), (body, notes.fingerprint(), t.dark, w.to_bits(), version), || {
        let src = format::read_source(body, notes);
        rune_kit::math::collect(&key, || Markdown::new(src).render(&read_style(t)))
    });
    el().key(key).w(w).cursor(Cursor::Text).on_press_tx(move |s: &mut App, tx| s.press(id, tx)).child(md)
}

/// The notes at the foot of the entry, each with its number.
fn foot_notes(t: &Theme, notes: &Notes, w: f32) -> El {
    rune::memo("foot-notes", (notes.fingerprint(), t.dark, w.to_bits()), || {
        let mut list = col().key("foot").w(w).pt(FOOT_TOP - 16.0).gap(10.0).child(el().w_full().h(1.0).fill(t.line));
        for note in &notes.list {
            list = list.child(row().w_full().gap(10.0).items_start().child(text(note.number.to_string()).font(theme::SMALL).color(t.muted).w(12.0))
                .child(Markdown::new(note.source.clone()).render(&read_style(t)).grow(1.0).min_w(0.0)));
        }
        list
    })
}

/// How Markdown reads on the page, in the page's own colours and type.
fn read_style(t: &Theme) -> MarkdownStyle {
    MarkdownStyle::neutral(t.dark).text(t.ink).muted(t.muted).link(t.ink).link_underline(t.muted).body_font(theme::TEXT)
        .inline_code_bg(t.ink.alpha(0.08)).code_block(t.ink.alpha(0.06), t.line).quote_rule(t.wire).rule(t.line).selection(t.selection)
}

fn pad(paragraph: bool) -> f32 {
    if paragraph { ENTRY_PAD } else { THOUGHT_PAD }
}

/// How tall a field `fw` wide comes out, for a block that has never been drawn: its lines,
/// wrapped at a rough characters-per-line for the type. Only a stand-in until it's drawn and
/// measured (see the heights cache in `page`).
fn estimate_height(body: &TextEdit, fw: f32, paragraph: bool) -> f32 {
    let (lh, size) = if paragraph { (theme::TEXT.line_height, theme::TEXT.size) } else { (theme::NOTE_LINE, theme::NOTE.size) };
    let per_line = (fw / (size * 0.5)).max(8.0) as usize;
    let mut lines = 0usize;
    for line in body.text.split('\n') {
        lines += line.chars().count().div_ceil(per_line).max(1);
    }
    (lines.max(1) as f32) * lh
}

/// A note's title, which wraps when it's long.
fn title(s: &App, t: &Theme, w: f32) -> El {
    text_input(&s.head, theme::HEADING).key(TITLE).label("Title").w(w).color(t.ink).caret_color(t.ink).caret_style(caret()).selection_color(t.selection)
        .placeholder(journal::UNTITLED, t.muted).spellcheck(s.spelling).no_focus_ring().on_edit(|s: &mut App| &mut s.head)
        .on_input_key(|s: &mut App, ev, tx| s.title_key(ev, tx))
        .on_input_change(|s: &mut App, tx| s.title_typed(tx))
        .on_focus_change(|s: &mut App, on, _| {
            if on {
                s.entered_title();
            }
        })
}

/// Out in the margin of the first paragraph of a page, until it branches.
fn hint(s: &App, t: &Theme, w: f32, places: &layout::IdMap<layout::Place>, left: f32, top: f32) -> Option<El> {
    let me = s.me.filter(|&me| s.tree.has(me))?;
    if s.tree.len() > 1 || s.tree[me].is_blank() {
        return None;
    }
    let p = places[&me];
    let x = left + p.w + 16.0;
    if x + 130.0 > w {
        return None;
    }
    Some(row().key("hint").role("button").label("New thought").absolute(x, top + p.mid() - 14.0).h(28.0)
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

/// The find bar, at the top right of the page. Its second row is for replacing.
fn find_bar(s: &App, t: &Theme, w: f32) -> El {
    let Some(f) = &s.find else { return el() };
    let bw = 420.0f32.min(w - 32.0);
    let n = f.hits.len();
    let count = match f.at {
        Some(at) => format!("{} of {n}", at + 1),
        None if !f.query.text.is_empty() => "No matches".into(),
        None => String::new(),
    };
    let can = n > 0;
    let query = text_input(&f.query, theme::ROW).key(FIND).label("Find").single_line().grow(1.0).min_w(0.0).color(t.ink).caret_color(t.ink).caret_style(caret())
        .selection_color(t.selection).placeholder("Find", t.muted).no_focus_ring().on_edit(|s: &mut App| s.find_query())
        .on_input_change(|s: &mut App, tx| s.find_typed(tx));
    let top = row().w_full().h(44.0).pl(12.0).pr(6.0).gap(4.0).items_center()
        .child(icon(&icons::SEARCH, 16.0).color(t.muted))
        .child(query)
        .child(text(count).font(theme::SMALL).color(t.muted).pl(4.0).pr(4.0))
        .child(off(tool("find-prev", "Previous", "Shift Enter", &icons::UP, false, t, |s, tx| s.step_find(false, tx)), can))
        .child(off(tool("find-next", "Next", "Enter", &icons::OPEN, false, t, |s, tx| s.step_find(true, tx)), can))
        .child(tool("find-replace", if f.replacing { "Hide replace" } else { "Show replace" }, &format!("{MOD}H"), if f.replacing { &icons::OPEN } else { &icons::ON }, false, t, |s, tx| s.toggle_replace(tx)))
        .child(tool("find-close", "Close", "Esc", &icons::CLOSE, false, t, |s, tx| s.close_find(tx)));
    let mut bar = floating(t).key("find-bar").role("dialog").label("Find and replace").w(bw).absolute((w - bw - 16.0).max(8.0), BAR_H + 12.0)
        .transition(Transition::scale(0.96).springs(theme::FADE)).child(top);
    if f.replacing {
        let with = text_input(&f.with, theme::ROW).key(REPLACE).label("Replace with").single_line().grow(1.0).min_w(0.0).color(t.ink).caret_color(t.ink).caret_style(caret())
            .selection_color(t.selection).placeholder("Replace with", t.muted).no_focus_ring().on_edit(|s: &mut App| s.find_with());
        let second = row().w_full().h(44.0).pl(12.0).pr(6.0).gap(6.0).items_center().border_sides([1.0, 0.0, 0.0, 0.0], t.line)
            .child(with)
            .child(off(button("find-replace-one", "Replace", t, |s, tx| s.replace_here(tx)), can))
            .child(off(button("find-replace-all", "Replace all", t, |s, tx| s.replace_all(tx)), can));
        bar = bar.child(second);
    }
    bar
}

fn toast(s: &App, t: &Theme, w: f32) -> Option<El> {
    let toast = s.toast.as_ref()?;
    let line = row().key("toast").role("status").max_w(w - 32.0).min_h(48.0).pl(16.0).pr(8.0).py(8.0).gap(8.0).items_center().radius(6.0).fill(t.raised).border(1.0, t.line)
        .shadow(8.0, 32.0, Color::BLACK.alpha(if t.dark { 0.4 } else { 0.12 }))
        .child(text(toast.text.clone()).font(theme::LABEL).color(t.ink).wrap().shrink().min_w(0.0).mr(8.0));
    let line = match toast.act {
        Some(Act::Undo | Act::Restore { .. }) => line.child(button("toast-undo", "Undo", t, |s, tx| s.act(true, tx))),
        Some(Act::Conflict) => line.child(button("toast-theirs", "Use theirs", t, |s, tx| s.act(false, tx))).child(button("toast-mine", "Keep mine", t, |s, tx| s.act(true, tx))),
        Some(Act::Restart) => line.child(button("toast-restart", "Restart", t, |s, tx| s.act(true, tx))),
        Some(Act::Download) => line.child(button("toast-download", "Download", t, |s, tx| s.act(true, tx))),
        Some(Act::Show(_)) => line.child(button("toast-show", "Show file", t, |s, tx| s.act(true, tx))),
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
    let offers = &p.offers;
    let at = p.at.min(offers.len().saturating_sub(1));
    let pw = 600.0f32.min(w - 32.0);
    let mut list = col().w_full().padding(6.0);
    for (n, offer) in offers.iter().enumerate() {
        let (face, note) = match &offer.go {
            Go::Open(Page::Day(d)) => (&icons::DAY, s.journal.days.get(d).map_or("Nothing written".into(), |day| format::unlinked(&day.title))),
            Go::Open(_) => (&icons::NOTE, "Note".into()),
            // A note with no title is called by its first line, which may be the very line found.
            Go::Block(Page::Note(p), ..) if s.journal.notes.get(p).is_some_and(|n| n.title.is_empty()) => (&icons::THOUGHT, "Note".into()),
            Go::Block(page, ..) => (&icons::THOUGHT, s.called(page)),
            Go::Run(c) => (&icons::RUN, shortcut(*c)),
            Go::Link(name) if name.parse::<Date>().is_ok() => (&icons::DAY, name.clone()),
            Go::Link(_) => (&icons::NOTE, "Link".into()),
        };
        // What was searched for stands out from what's around it.
        let label = offer.label.clone();
        let lit: Vec<Span> = offer.marks.iter().map(|m| Span::new(m.start, m.end).weight(650.0).color(t.ink)).collect();
        let color = if lit.is_empty() { t.ink } else { t.soft };
        let pick = offer.go.clone();
        let mut r = row().key(format!("offer-{n}")).role("option").label(label.clone()).w_full().h(36.0).px(10.0).gap(10.0).items_center().radius(4.0).motion(Spring::NONE).cursor(Cursor::Pointer)
            .on_hover(move |s: &mut App| {
                if let Some(p) = &mut s.palette {
                    p.at = n;
                }
            })
            .on_press_tx(move |s: &mut App, tx| s.choose(pick.clone(), tx))
            .child(icon(face, 16.0).color(t.muted))
            .child(text(label).font(theme::LABEL).color(color).spans(lit).truncate().grow(1.0).min_w(0.0))
            .child(text(note).font(theme::SMALL).color(t.muted).truncate().max_w(pw * 0.4));
        if n == at {
            r = r.fill(t.on);
        }
        list = list.child(r);
    }
    if offers.is_empty() {
        list = list.child(text("No matches").font(theme::LABEL).color(t.muted).px(10.0).py(10.0));
    }
    floating(t).key("palette").role("dialog").label("Search").w(pw).max_h(h * 0.7).absolute((w - pw) / 2.0, (h * 0.12).max(16.0))
        .transition(Transition::scale(0.96).springs(theme::FADE)).modal_tx(true, |s: &mut App, tx| s.close_palette(tx))
        .child(row().w_full().h(52.0).px(16.0).gap(10.0).items_center().border_sides([0.0, 0.0, 1.0, 0.0], t.line)
            .child(icon(&icons::SEARCH, 16.0).color(t.muted))
            .child(text_input(&p.query, theme::TITLE.lh(20.0)).key("query").label("Search").single_line().grow(1.0).min_w(0.0).color(t.ink).caret_color(t.ink).caret_style(caret()).selection_color(t.selection)
                .placeholder("Search", t.muted).no_focus_ring().on_edit(|s: &mut App| s.query())
                .on_input_change(|s: &mut App, tx| {
                    s.look();
                    tx.scroll_to_instant("offers", 0.0, 0.0);
                })))
        .child(col().key("offers").role("listbox").w_full().shrink().min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(list))
}

fn shortcut(c: Command) -> String {
    match c {
        Command::New => format!("{MOD}N"),
        Command::Today => format!("{MOD}T"),
        Command::Fold => format!("{MOD}."),
        Command::Alone => format!("{MOD}E"),
        Command::Sidebar => format!("{MOD}\\"),
        Command::Keys => format!("{MOD}/"),
        Command::Bigger => format!("{MOD}+"),
        Command::Smaller => format!("{MOD}−"),
        Command::Find => format!("{MOD}F"),
        Command::Lock => format!("{MOD}L"),
        _ => String::new(),
    }
}

/// A setting that's on or off.
fn switch(key: &str, label: &str, on: bool, t: &Theme, f: impl Fn(&mut App, &mut Tx) + 'static) -> El {
    let knob = el().key(format!("{key}-knob")).a11y_hidden().inert().size(14.0, 14.0).radius(7.0).fill(t.page).absolute(if on { 16.0 } else { 2.0 }, 2.0).motion(theme::MOVE);
    el().key(key.to_owned()).role("switch").label(label).checked(on).size(32.0, 18.0).radius(9.0).fill(if on { t.ink } else { t.ink.alpha(0.18) }).focusable(true)
        .preserve_focus_on_press(true).cursor(Cursor::Pointer).on_press_tx(f).child(knob)
}

/// One of a few, side by side, with the one that's picked raised. `pick` is given its place.
fn choice(key: &str, label: &str, options: &[(&str, bool)], t: &Theme, pick: fn(&mut App, usize, &mut Tx)) -> El {
    let mut group = row().key(key.to_owned()).role("radiogroup").label(label).h(32.0).padding(2.0).gap(2.0).radius(6.0).border(1.0, t.line);
    for (n, &(name, picked)) in options.iter().enumerate() {
        let b = press(format!("{key}-{}", name.to_lowercase()), name, t, move |s, tx| pick(s, n, tx)).role("radio").checked(picked).h(26.0).px(10.0).press_scale(1.0);
        let b = if picked { b.fill(t.on) } else { b };
        group = group.child(b.child(text(name.to_owned()).font(theme::LABEL).color(if picked { t.ink } else { t.muted })));
    }
    group
}

/// A line of the settings: what it is, a word on where it stands, and what changes it.
fn setting(name: &str, note: Option<String>, control: El, t: &Theme) -> El {
    let mut words = col().grow(1.0).min_w(0.0).gap(2.0).child(text(name.to_owned()).font(theme::LABEL).color(t.ink).truncate());
    if let Some(note) = note {
        words = words.child(text(note).font(theme::SMALL).color(t.muted).truncate());
    }
    row().w_full().min_h(44.0).py(6.0).gap(16.0).items_center().child(words).child(control)
}

/// A sync time as the settings say it: `2026-12-09 14:03`.
fn sync_when(at: i64) -> String {
    jiff::Timestamp::from_second(at)
        .map(|t| t.to_zoned_datetime(jiff::tz::TimeZone::system()).strftime("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default()
}

fn settings(s: &App, t: &Theme, w: f32, h: f32) -> El {
    let group = |name: &str, rows: Vec<El>| rows.into_iter().fold(col().w_full().child(text(name.to_uppercase()).font(theme::HEAD).color(t.muted).pb(4.0)), |g, r| g.child(r));
    let primary = |key: &str, label: &str, f: fn(&mut App, &mut Tx)| press(key.to_owned(), label, t, f).px(12.0).fill(t.ink).child(text(label.to_owned()).font(theme::LABEL).color(t.page));

    const THEMES: [Option<bool>; 3] = [None, Some(false), Some(true)];
    let look = choice("theme", "Theme", &[("System", s.dark.is_none()), ("Light", s.dark == Some(false)), ("Dark", s.dark == Some(true))], t, |s, n, tx| s.set_theme(THEMES[n], tx));
    let step = |key: &str, label: &str, face: &'static Icon, by: f32, can: bool| {
        off(press(key.to_owned(), label, t, move |s, tx| {
            s.set_zoom(s.zoom + by);
            tx.instant();
        }).size(28.0, 28.0).help(label.to_owned()).child(icon(face, 16.0).color(t.ink)), can)
    };
    let size = row().items_center().gap(2.0)
        .child(step("smaller", "Smaller text", &icons::MINUS, -0.1, s.zoom > 0.7))
        .child(press("size-reset", "Reset text size", t, |s, tx| {
            s.set_zoom(1.0);
            tx.instant();
        }).h(28.0).w(52.0).help(format!("Reset   {MOD}0")).child(text(format!("{:.0}%", s.zoom * 100.0)).font(theme::LABEL).color(t.ink)))
        .child(step("bigger", "Bigger text", &icons::PLUS, 0.1, s.zoom < 3.0));
    let appearance = group("Appearance", vec![
        setting("Theme", None, look, t),
        setting("Text size", None, size, t),
        setting("Sort notes", None, choice("sort-notes", "Sort notes", &[("Last edited", !s.by_name), ("Name", s.by_name)], t, |s, n, _| s.sort_by_name(n == 1)), t),
        setting("Fold long thoughts", None, switch("fold-setting", "Fold long thoughts", s.fold, t, |s, tx| s.run(Command::Fold, tx)), t),
        setting("Spell check", None, switch("spelling-setting", "Spell check", s.spelling, t, |s, tx| s.run(Command::Spelling, tx)), t),
    ]);

    let folder = &s.journal.folder;
    let encrypted = s.journal.is_encrypted();
    let mut locking = row().items_center().gap(6.0);
    if encrypted {
        locking = locking.child(button("lock-now", "Lock", t, |s, tx| {
            s.settings = false;
            s.run(Command::Lock, tx);
        })).child(button("decrypt", "Decrypt…", t, |s, tx| {
            s.settings = false;
            s.run(Command::Decrypt, tx);
        }));
    } else {
        locking = locking.child(button("encrypt", "Encrypt…", t, |s, tx| {
            s.settings = false;
            s.run(Command::Encrypt, tx);
        }));
    }
    let vault = group("Vault", vec![
        setting(&vault_name(folder), Some(folder.display().to_string()), button("show-vault", "Show in files", t, |s, tx| {
            let folder = s.journal.folder.clone();
            s.reveal(&folder, tx);
        }), t),
        setting("Encryption", Some(if encrypted { "Locks after 10 minutes away" } else { "Off" }.into()), locking, t),
    ]);

    let can = update::can();
    let note = match &s.updates {
        _ if !can => Some("This copy doesn’t update itself".to_owned()),
        Updates::Unknown => None,
        Updates::Checking => Some("Checking…".into()),
        Updates::Current => Some("Up to date".into()),
        Updates::Failed => Some("Couldn’t check".into()),
        Updates::Ready(v) => Some(format!("{v} is ready")),
        Updates::Out(v) => Some(format!("{v} is out")),
    };
    let act = match &s.updates {
        Updates::Ready(_) => primary("restart", "Restart", |s, tx| s.run(Command::Restart, tx)),
        Updates::Out(_) => primary("download", "Download", |_, tx| drop(tx.open_url(update::PAGE))),
        u => off(button("check-now", "Check now", t, |s, _| s.check_updates()), can && *u != Updates::Checking),
    };
    let updates = group("Updates", vec![
        setting(&format!("Whorl {}", env!("CARGO_PKG_VERSION")), note, act, t),
        setting("Update automatically", None, off(switch("auto-update", "Update automatically", update::ON.load(std::sync::atomic::Ordering::Relaxed), t, |s, tx| s.run(Command::Updates, tx)), can), t),
    ]);

    // A sync field is a setting like the others: its name on the left, a word under it, and the
    // boxed field on the right.
    let sync_field = |key: &'static str, edit: &TextEdit, label: &'static str, note: &'static str, hint: &'static str, access: fn(&mut App) -> &mut TextEdit, secure: bool| {
        let input = text_input(edit, theme::LABEL).key(key).label(label).single_line().grow(1.0).min_w(0.0).color(t.ink).caret_color(t.ink).caret_style(caret())
            .selection_color(t.selection).placeholder(hint, t.muted).no_focus_ring().on_edit(access);
        let input = if secure { input.secure() } else { input };
        let boxed = row().w(252.0).h(36.0).px(10.0).items_center().radius(4.0).border(1.0, t.line).child(input);
        setting(label, Some(note.into()), boxed, t)
    };
    let sync_note = match &s.sync_status {
        SyncStatus::NotSet => "Not set up".to_owned(),
        SyncStatus::Syncing => "Syncing…".into(),
        SyncStatus::Synced(Some(at)) => format!("Last synced {}", sync_when(*at)),
        SyncStatus::Synced(None) => "Not synced yet".into(),
        SyncStatus::Offline => "Offline".into(),
        SyncStatus::Failed(e) => e.clone(),
    };
    // The status is said in full beside its button, so a long word wraps rather than runs off.
    let status_words = col().grow(1.0).min_w(0.0).gap(2.0)
        .child(text("Status").font(theme::LABEL).color(t.ink))
        .child(text(sync_note).font(theme::SMALL).color(t.muted).wrap());
    let status = row().w_full().min_h(44.0).py(6.0).gap(16.0).items_center().child(status_words)
        .child(off(button("sync-now", "Sync now", t, |s, tx| s.sync_now(tx)), s.sync_status != SyncStatus::Syncing));
    // The server updates itself from here: any device can ask, and the server
    // installs only the signed release (SYNC.md). The note says what it last
    // reported; checking its version happens when these settings open.
    // As typed, like Sync now: asking applies the fields before it asks.
    let server_typed = !s.sync_server.text.trim().is_empty() && !s.sync_token.text.trim().is_empty();
    let server_note = match &s.server_update {
        ServerUpdate::Unknown => if server_typed { "Not checked".into() } else { "Set up sync above".into() },
        ServerUpdate::Checking => "Checking…".into(),
        ServerUpdate::Known(v) => format!("Version {v}"),
        ServerUpdate::Current(v) => format!("Version {v} · newest"),
        ServerUpdate::Updating(to) if to.is_empty() => "Updating…".into(),
        ServerUpdate::Updating(to) => format!("Updating to {to}…"),
        ServerUpdate::Updated(v) => format!("Updated to {v}"),
        ServerUpdate::Failed(e) => e.clone(),
        ServerUpdate::TooOld => "Too old to update itself — update it on its host once".into(),
    };
    let server_words = col().grow(1.0).min_w(0.0).gap(2.0)
        .child(text("Server update").font(theme::LABEL).color(t.ink))
        .child(text(server_note).font(theme::SMALL).color(t.muted).wrap());
    let server_busy = s.server_update == ServerUpdate::Checking;
    let server_row = row().w_full().min_h(44.0).py(6.0).gap(16.0).items_center().child(server_words)
        .child(off(button("update-server", "Update server", t, |s, _| s.update_server_now()), server_typed && !server_busy && s.server_update != ServerUpdate::TooOld));
    let sync = group("Sync", vec![
        sync_field(SYNC_SERVER, &s.sync_server, "Server", "Your server’s address", "https://whorl.example.com", App::sync_server_field, false),
        sync_field(SYNC_TOKEN, &s.sync_token, "Token", "From your server", "Paste the token from your server", App::sync_token_field, true),
        sync_field(SYNC_VAULT, &s.sync_vault, "Vault on server", "Same on every device", "Journal", App::sync_vault_field, false),
        status,
        server_row,
    ]);

    let line = || el().a11y_hidden().w_full().h(1.0).my(12.0).fill(t.line);
    let body = col().w_full().px(20.0).py(16.0).child(appearance).child(line()).child(vault).child(line()).child(updates).child(line()).child(sync);
    let dw = 480.0f32.min(w - 32.0);
    let top = (h * 0.12).max(16.0);
    floating(t).key("settings-dialog").role("dialog").label("Settings").w(dw).max_h(h - top - 16.0).absolute((w - dw) / 2.0, top)
        .transition(Transition::scale(0.96).springs(theme::FADE)).modal(true, |s: &mut App| s.settings = false)
        .child(row().w_full().h(52.0).pl(20.0).pr(10.0).items_center().border_sides([0.0, 0.0, 1.0, 0.0], t.line).child(text("Settings").font(theme::TITLE).color(t.ink).grow(1.0))
            .child(tool("settings-close", "Close", "Esc", &icons::CLOSE, false, t, |s, _| s.settings = false)))
        .child(col().key("settings-scroll").w_full().shrink().min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(body))
}

/// The lock screen: the vault's name, and where its passphrase goes. Nothing else of it is shown.
fn lock_screen(s: &App, t: &Theme, w: f32, h: f32) -> El {
    let wrong = s.unlock_wrong;
    let said = if wrong { "Wrong passphrase.".to_owned() } else { s.locked_why.unwrap_or_default().to_owned() };
    let field = row().w_full().h(40.0).px(12.0).items_center().radius(4.0).border(1.0, if wrong { t.ink } else { t.line }).child(
        text_input(&s.unlock, theme::TITLE).key(UNLOCK).label("Passphrase").single_line().secure().grow(1.0).min_w(0.0).color(t.ink).caret_color(t.ink).caret_style(caret())
            .selection_color(t.selection).placeholder("Passphrase", t.muted).no_focus_ring().on_edit(|s: &mut App| &mut s.unlock)
            .on_submit(|s: &mut App, tx| s.unlock_now(tx)),
    );
    let go = press("unlock", "Unlock", t, |s, tx| s.unlock_now(tx)).w_full().h(40.0).fill(t.ink).child(text("Unlock").font(theme::TITLE).color(t.page));
    let mark = el().size(40.0, 40.0).radius(8.0).border(1.0, t.line).center().child(icon(&icons::LOCK, 18.0).color(t.ink));
    let name = col().w_full().gap(4.0).child(text(vault_name(&s.journal.folder)).font(theme::HEADING).color(t.ink).truncate().w_full()).child(text("LOCKED").font(theme::HEAD).color(t.muted));
    let card = col().w(320.0).gap(16.0).role("dialog").label("Lock screen").child(mark).child(name).child(field)
        .child(text(said).font(theme::LABEL).color(if wrong { t.ink } else { t.muted }).wrap().w_full().min_h(20.0))
        .child(go);
    col().key("lock-screen").w_full().h_full().fill(t.page).items_center().justify_center().child(dots(s, t, w)).child(card.pb(h * 0.08))
}

/// The dialog for choosing a passphrase, or for taking the encryption off.
fn vault_dialog(s: &App, t: &Theme, w: f32, h: f32) -> El {
    let dw = 440.0f32.min(w - 32.0);
    let (title, body, go): (&str, El, El) = match s.vault.as_ref() {
        Some(VaultDialog::Encrypt { pass, again, say }) => {
            let field = |key: &'static str, edit: &TextEdit, label: &'static str, hint: &'static str, access: fn(&mut App) -> &mut TextEdit| {
                col().w_full().gap(6.0).child(text(label).font(theme::GROUP).color(t.muted)).child(
                    row().w_full().h(36.0).px(10.0).items_center().radius(4.0).border(1.0, t.line).child(
                        text_input(edit, theme::LABEL).key(key).label(label).single_line().secure().grow(1.0).min_w(0.0).color(t.ink).caret_color(t.ink).caret_style(caret())
                            .selection_color(t.selection).placeholder(hint, t.muted).no_focus_ring().on_edit(access).on_submit(move |s: &mut App, tx| {
                                if key == PASS { tx.focus_when_shown(AGAIN, false) } else { s.encrypt_now(tx) }
                            }),
                    ),
                )
            };
            let note = text(say.clone().unwrap_or_default()).font(theme::LABEL).color(t.ink);
            let body = col().w_full().gap(14.0)
                .child(text("Pages are encrypted. File and folder names aren’t.").font(theme::LABEL).color(t.ink).wrap().w_full())
                .child(text("Lose the passphrase and nothing can be read again.").font(theme::TITLE).color(t.ink).wrap().w_full())
                .child(field(PASS, pass, "Passphrase", "At least 8 characters", App::pass_field))
                .child(field(AGAIN, again, "Again", "Same passphrase", App::again_field))
                .child(note.wrap().w_full().min_h(20.0));
            let go = press("vault-go", "Encrypt", t, |s, tx| s.encrypt_now(tx)).px(14.0).fill(t.ink).child(text("Encrypt").font(theme::LABEL).color(t.page));
            ("Encrypt vault", body, go)
        }
        Some(VaultDialog::Decrypt) | None => {
            let body = col().w_full().child(text("Pages become plain text. Anyone with this folder can read them.").font(theme::LABEL).color(t.ink).wrap().w_full());
            let go = press("vault-go", "Decrypt", t, |s, tx| s.decrypt_now(tx)).px(14.0).fill(t.ink).child(text("Decrypt").font(theme::LABEL).color(t.page));
            ("Decrypt vault", body, go)
        }
    };
    let bottom = row().w_full().gap(8.0).justify_end().child(button("vault-cancel", "Cancel", t, |s, _| s.vault = None)).child(go);
    floating(t).key("vault-dialog").role("dialog").label(title).w(dw).max_h(h - 32.0).absolute((w - dw) / 2.0, (h * 0.16).max(16.0))
        .transition(Transition::scale(0.96).springs(theme::FADE)).modal(true, |s: &mut App| s.vault = None)
        .child(row().w_full().h(52.0).pl(20.0).pr(10.0).items_center().border_sides([0.0, 0.0, 1.0, 0.0], t.line)
            .child(text(title).font(theme::TITLE).color(t.ink).grow(1.0))
            .child(tool("vault-close", "Close", "Esc", &icons::CLOSE, false, t, |s, _| s.vault = None)))
        .child(col().w_full().padding(20.0).gap(20.0).child(body).child(bottom))
}

fn keys(t: &Theme, w: f32, h: f32) -> El {
    let groups: [(&str, &[(&str, &str)]); 4] = [
        ("Writing", &[("Enter", "New line"), ("Tab", "New thought"), ("{}Enter", "New thought or paragraph below"), ("{}Enter on an empty thought", "Back out"), ("- and a space", "List · Tab at start nests"), ("[ ] and a space", "Tick box (list or thought)"), ("{}Shift H", "Highlight")]),
        ("Getting around", &[("Arrow keys", "Move around the page"), (if cfg!(target_os = "macos") { "Option and an arrow" } else { "Alt and an arrow" }, "From thought to thought"), ("Shift Tab", "Back to parent thought"), ("{}Click", "Open [[link]]"), ("Esc", "Show everything")]),
        ("Rearranging", &[(if cfg!(target_os = "macos") { "Option Shift and an arrow" } else { "Alt Shift and an arrow" }, "Move with its thoughts"), ("{}Shift Backspace", "Delete it"), ("{}Z", "Undo anything")]),
        ("Journal", &[("{}N", "New note"), ("{}K", "Search or day"), ("{}[   {}]", "Earlier or later day"), ("{}T", "Today"), ("{}E", "Hide or show thoughts"), ("{}.", "Fold or unfold long thoughts"), ("{}+   {}−", "Text size"), ("{}F", "Find in page"), ("{}H", "Find and replace"), ("{}L", "Lock vault"), ("{},", "Settings")]),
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
    floating(t).key("keys-dialog").role("dialog").label("Shortcuts").w(dw).max_h(dh).absolute((w - dw) / 2.0, ((h - dh) / 2.0).max(16.0))
        .transition(Transition::scale(0.96).springs(theme::FADE)).modal(true, |s: &mut App| s.keys = false)
        .child(row().w_full().h(52.0).pl(20.0).pr(10.0).items_center().border_sides([0.0, 0.0, 1.0, 0.0], t.line).child(text("Shortcuts").font(theme::TITLE).color(t.ink).grow(1.0))
            .child(tool("keys-close", "Close", "Esc", &icons::CLOSE, false, t, |s, _| s.keys = false)))
        .child(col().key("keys-scroll").w_full().shrink().min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(body))
}

/// The earlier versions of the page: when each was kept, and what bringing it back would change.
fn versions(s: &App, t: &Theme, w: f32, h: f32) -> Option<El> {
    let v = s.versions.as_ref()?;
    let (dw, dh) = (820.0f32.min(w - 32.0), (h - 96.0).clamp(240.0, 620.0));
    let list_w = 260.0f32.min(dw * 0.4);
    Some(rune::memo("versions-dialog", (v.at, v.list.len(), dw.to_bits(), dh.to_bits(), w.to_bits(), h.to_bits(), t.dark), || {
        let mut rows = col().w_full().px(8.0).pb(8.0);
        let mut day = None;
        for (n, version) in v.list.iter().enumerate() {
            let date = version.when.date();
            if day != Some(date) {
                day = Some(date);
                rows = rows.child(row().w_full().h(28.0).px(8.0).items_center().child(text(journal::name(date)).font(theme::GROUP).color(t.muted)));
            }
            let on = n == v.at;
            let r = row().key(format!("version-{n}")).role("option").label(history::label(&version.when)).w_full().h(32.0).px(8.0).items_center().radius(4.0)
                .motion(Spring::NONE).hover(t.hover).press(t.on).focusable(true).cursor(Cursor::Pointer)
                .on_press_tx(move |s: &mut App, _| s.select_version(n))
                .child(text(version.when.strftime("%H:%M").to_string()).font(theme::LABEL).color(if on { t.ink } else { t.soft }));
            rows = rows.child(if on { r.fill(t.on) } else { r });
        }
        let list = col().key("versions-list").role("listbox").label("Versions").w(list_w).h_full().min_h(0.0).border_sides([0.0, 1.0, 0.0, 0.0], t.line)
            .scroll(ScrollSpec { stick_bottom: false }).child(rows);

        let mut preview = col().grow(1.0).min_w(0.0).h_full().min_h(0.0);
        let picked = v.list.get(v.at);
        match picked {
            Some(version) => {
                preview = preview.child(col().w_full().px(24.0).pt(20.0).pb(14.0).gap(4.0)
                    .child(text(history::label(&version.when)).font(theme::TITLE).color(t.ink))
                    .child(text(summary(&v.lines)).font(theme::LABEL).color(t.muted)));
                let mut body = col().w_full().px(24.0).pb(20.0);
                for change in &v.lines {
                    body = body.child(change_row(change, t));
                }
                preview = preview.child(col().key("versions-text").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(body));
            }
            None => {
                preview = preview.child(col().w_full().grow(1.0).px(24.0).py(24.0).justify_center()
                    .child(text("No versions kept yet").font(theme::LABEL).color(t.muted).wrap()));
            }
        }

        let mut foot = row().w_full().h(56.0).px(16.0).items_center().justify_end().border_sides([1.0, 0.0, 0.0, 0.0], t.line);
        if picked.is_some() {
            foot = foot.child(button("bring-back", "Restore", t, |s, tx| s.bring_back(tx)));
        }
        let head = row().w_full().h(52.0).pl(20.0).pr(10.0).gap(10.0).items_center().border_sides([0.0, 0.0, 1.0, 0.0], t.line)
            .child(text("History").font(theme::TITLE).color(t.ink))
            .child(text(s.name()).font(theme::LABEL).color(t.muted).truncate().grow(1.0).min_w(0.0))
            .child(tool("versions-close", "Close", "Esc", &icons::CLOSE, false, t, |s, tx| s.close_versions(tx)));

        floating(t).key("versions-dialog").role("dialog").label("History").w(dw).h(dh).absolute((w - dw) / 2.0, ((h - dh) / 2.0).max(16.0))
            .transition(Transition::scale(0.96).springs(theme::FADE)).modal_tx(true, |s: &mut App, tx| s.close_versions(tx))
            .child(col().w_full().h_full().child(head).child(row().w_full().grow(1.0).min_h(0.0).child(list).child(preview)).child(foot))
    }))
}

/// How many lines bringing a version back would add, and take out.
fn summary(lines: &[Change]) -> String {
    let count = |n: usize, sign: &str| if n == 1 { format!("{sign}1 line") } else { format!("{sign}{n} lines") };
    let added = lines.iter().filter(|c| matches!(c, Change::Added(_))).count();
    let taken = lines.iter().filter(|c| matches!(c, Change::Removed(_))).count();
    let mut parts = vec![];
    if added > 0 {
        parts.push(count(added, "+"));
    }
    if taken > 0 {
        parts.push(count(taken, "−"));
    }
    if parts.is_empty() { "Same as now".into() } else { parts.join(" · ") }
}

/// One line of a version. What bringing it back adds is marked and lit, and what it takes out is struck through.
fn change_row(change: &Change, t: &Theme) -> El {
    let (mark, line, color, fill) = match change {
        Change::Same(l) => ("", l, t.soft, None),
        Change::Added(l) => ("+", l, t.ink, Some(t.on)),
        Change::Removed(l) => ("−", l, t.muted, None),
    };
    let mut words = text(line.clone()).font(theme::NOTE).color(color).wrap().grow(1.0).min_w(0.0);
    if matches!(change, Change::Removed(_)) {
        words = words.strike(0, line.len(), None);
    }
    let r = row().w_full().min_h(theme::NOTE_LINE).items_start().gap(6.0).child(text(mark).font(theme::NOTE).color(t.muted).w(12.0)).child(words);
    match fill {
        Some(fill) => r.fill(fill).radius(3.0).px(4.0),
        None => r,
    }
}

// ---- statistics ----

/// The shade of a day on the grid: faint for nothing, fuller the more was written.
fn heat(t: &Theme, shade: u8) -> Color {
    t.ink.alpha(match shade {
        0 => 0.07,
        1 => 0.22,
        2 => 0.42,
        3 => 0.66,
        _ => 0.92,
    })
}

/// The numbers about the writing, and a year of days on a grid. A day opens when its square is
/// pressed.
fn statistics(s: &App, t: &Theme, w: f32, h: f32, year: i16) -> El {
    let today = journal::today();
    let totals = stats::Totals::of(&s.journal, today);
    let by_day = stats::words_by_day(&s.journal);
    let (days, words) = stats::year_totals(&s.journal, year);
    let dw = 760.0f32.min(w - 32.0);
    const PAD: f32 = 24.0;
    let weeks = stats::weeks(year);
    // Each week is a column, and the names of the days sit to the left of the first.
    let (lead, gap) = (34.0, 3.0);
    let cell = ((dw - 2.0 * PAD - lead + gap) / weeks.len().max(1) as f32 - gap).floor().clamp(4.0, 12.0);

    let figure = |label: &str, value: String, unit: &str, note: String| {
        col().grow(1.0).min_w(0.0).gap(6.0)
            .child(text(label.to_uppercase()).font(theme::HEAD).color(t.muted).truncate())
            .child(row().items_end().gap(6.0).child(text(value).font(theme::FIGURE).color(t.ink)).child(text(unit.to_owned()).font(theme::LABEL).color(t.muted)))
            .child(text(note).font(theme::SMALL).color(t.muted).truncate())
    };
    let page = journal::words_in(&s.tree);
    let through = if by_day.contains_key(&today) { "to today" } else if totals.current > 0 { "to yesterday" } else { "" };
    let unit = |n: usize| if n == 1 { "day" } else { "days" };
    let average = totals.words.checked_div(totals.days).map_or(String::new(), |a| format!("about {} a day", stats::thousands(a)));
    let figures = row().w_full().gap(16.0)
        .child(figure("This page", stats::thousands(page), "words", s.name()))
        .child(figure("All words", stats::thousands(totals.words), "", average))
        .child(figure("Notes", totals.notes.to_string(), if totals.notes == 1 { "note" } else { "notes" }, format!("{} words", stats::thousands(totals.note_words))))
        .child(figure("Days written", totals.days.to_string(), "", totals.first.map_or(String::new(), |d| format!("since {}", d.strftime("%B %Y")))))
        .child(figure("Current streak", totals.current.to_string(), unit(totals.current), through.to_owned()))
        .child(figure("Longest streak", totals.longest.to_string(), unit(totals.longest), String::new()));

    // The grid: a month's name over the week its first day is in, the days down the side.
    let on = |d: Date| d.year() == year && d <= today;
    let mut months = row().gap(gap).pl(lead);
    let mut weeks_row = row().gap(gap);
    for week in &weeks {
        let first = week.iter().find(|d| d.year() == year && d.day() == 1);
        months = months.child(el().w(cell).h(16.0).child(text(first.map_or(String::new(), |d| d.strftime("%b").to_string())).font(theme::SMALL).color(t.muted)));
        let mut column = col().gap(gap);
        for &d in week {
            let mut square = el().size(cell, cell);
            if on(d) {
                let day = by_day.get(&d).copied();
                let what = match day {
                    Some(words) => format!("{}   {} words", journal::long(d), stats::thousands(words)),
                    None => format!("{}   Nothing written", journal::long(d)),
                };
                square = el().key(format!("stat-{d}")).role("button").label(what.clone()).size(cell, cell).radius(2.0).fill(heat(t, stats::shade(day))).help(what)
                    .cursor(Cursor::Pointer).hover(t.ink.alpha(0.5)).on_press_tx(move |s: &mut App, tx| {
                        s.stats = None;
                        s.go(Page::Day(d), tx);
                    });
                if d == today {
                    square = square.border(1.0, t.ink);
                }
            }
            column = column.child(square);
        }
        weeks_row = weeks_row.child(column);
    }
    let mut names = col().w(lead).gap(gap);
    for label in ["Mon", "", "Wed", "", "Fri", "", ""] {
        names = names.child(el().h(cell).child(text(label).font(theme::SMALL).color(t.muted)));
    }
    let grid = col().gap(6.0).child(months).child(row().child(names).child(weeks_row));
    let mut legend = row().items_center().gap(4.0).child(text("Less").font(theme::SMALL).color(t.muted).mr(2.0));
    for shade in 0..5 {
        legend = legend.child(el().size(cell, cell).radius(2.0).fill(heat(t, shade)));
    }
    let legend = legend.child(text("More").font(theme::SMALL).color(t.muted).ml(2.0));

    let this = today.year();
    let back = totals.first.is_none_or(|d| year > d.year());
    let head = row().w_full().h(52.0).pl(20.0).pr(10.0).items_center().border_sides([0.0, 0.0, 1.0, 0.0], t.line)
        .child(text("Statistics").font(theme::TITLE).color(t.ink).grow(1.0))
        .child(off(tool("stats-earlier", "Earlier year", "", &icons::BACK, false, t, move |s, _| {
            if back {
                s.stats = s.stats.map(|y| y - 1);
            }
        }), back))
        .child(row().w(56.0).justify_center().child(text(year.to_string()).font(theme::LABEL).color(t.ink)))
        .child(off(tool("stats-later", "Later year", "", &icons::ON, false, t, move |s, _| {
            if year < this {
                s.stats = s.stats.map(|y| y + 1);
            }
        }), year < this))
        .child(tool("stats-close", "Close", "Esc", &icons::CLOSE, false, t, |s, _| s.stats = None));
    let body = col().w_full().padding(PAD).gap(28.0).child(figures).child(col().w_full().gap(12.0)
        .child(row().w_full().items_end().child(text(format!("Writing in {year}").to_uppercase()).font(theme::HEAD).color(t.muted).grow(1.0))
            .child(text(format!("{days} days, {} words", stats::thousands(words))).font(theme::SMALL).color(t.muted)))
        .child(grid)
        .child(row().w_full().justify_end().child(legend)));
    let top = (h * 0.12).max(16.0);
    floating(t).key("stats-dialog").role("dialog").label("Statistics").w(dw).max_h(h - top - 16.0).absolute((w - dw) / 2.0, top)
        .transition(Transition::scale(0.96).springs(theme::FADE)).modal(true, |s: &mut App| s.stats = None)
        .child(head)
        .child(col().key("stats-scroll").w_full().shrink().min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(body))
}
