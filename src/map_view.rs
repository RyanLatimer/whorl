//! The map, in the place of the page: the lines as curves on a canvas, and each label as a pill
//! that can be pressed.

use rune::{Cursor, El, LineCap, ScrollSpec, Shape, Spring, Transition, canvas, col, el, icon, row, text};

use crate::app::App;
use crate::icons;
use crate::map::{Edge, Kind, Map, NODE_H, Node, Scope};
use crate::theme::{self, Theme};

/// The bar above the map, which is as tall as the one over the page.
const HEAD_H: f32 = 48.0;

pub fn map(s: &App, t: &Theme, w: f32, h: f32) -> El {
    let Some(m) = &s.map else { return el() };
    let (lit, here) = marks(s, m);
    let hint = match m.scope {
        Scope::Page => "Click a thought to go to it",
        Scope::Vault => "Click a page to open it",
    };
    let head = row().key("map-head").w_full().h(HEAD_H).px(16.0).gap(12.0).items_center().border_sides([0.0, 0.0, 1.0, 0.0], t.line)
        .child(switch(m.scope, t))
        .child(el().grow(1.0))
        .child(text(hint).font(theme::SMALL).color(t.muted))
        .child(close(t));
    let body = if m.nodes.is_empty() {
        let empty = match m.scope {
            Scope::Page => "Nothing written yet, so there’s nothing to map.",
            Scope::Vault => "Nothing written yet. Days and notes show up here once they have something in them.",
        };
        col().w_full().grow(1.0).min_h(0.0).center().child(text(empty).font(theme::LABEL).color(t.muted))
    } else {
        let which = match m.scope {
            Scope::Page => "page",
            Scope::Vault => "vault",
        };
        let [pw, ph] = m.size;
        // Centred when it's smaller than the window, and from the top-left when it's bigger.
        let (ox, oy) = ((w - pw).max(0.0) / 2.0, (h - HEAD_H - ph).max(0.0) / 2.0);
        // Each picture is its own element, so the other one's scroll doesn't carry over.
        let mut picture = el().key(format!("map-picture-{which}")).ml(ox).mt(oy).w(pw).h(ph).child(canvas(lines(m, &lit, t)).absolute(0.0, 0.0).size(pw, ph).inert());
        for (n, node) in m.nodes.iter().enumerate() {
            picture = picture.child(pill(node, n, here[n], lit[n], m.scope, t));
        }
        col().key(format!("map-body-{which}")).w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).scroll_xy().child(picture)
    };
    col().key("map-view").w(w).h(h).fill(t.page).transition(Transition::opacity().springs(theme::FADE)).child(head).child(body)
}

/// Which nodes are on the way to where you are, and which is you. On a page, that's the chain of
/// thoughts the caret is in. In the vault, it's the page that's open.
fn marks(s: &App, m: &Map) -> (Vec<bool>, Vec<bool>) {
    match m.scope {
        Scope::Page => {
            let me = s.me.filter(|&me| s.tree.has(me));
            let chain = me.map(|me| s.tree.chain(me)).unwrap_or_default();
            let lit = m.nodes.iter().map(|n| n.block.is_some_and(|b| chain.contains(&b))).collect();
            let here = m.nodes.iter().map(|n| n.block.is_some() && n.block == me).collect();
            (lit, here)
        }
        Scope::Vault => {
            let here: Vec<bool> = m.nodes.iter().map(|n| n.page == s.page).collect();
            (here.clone(), here)
        }
    }
}

/// Every line, faint ones first so the lit ones are never under a plain one.
fn lines(m: &Map, lit: &[bool], t: &Theme) -> Shape {
    // On a page, a line is lit when both ends are on the way to the caret. In the vault, when
    // either end is the page that's open.
    let touches = |e: &Edge| match m.scope {
        Scope::Page => lit[e.from] && lit[e.to],
        Scope::Vault => lit[e.from] || lit[e.to],
    };
    let mut shape = Shape::new();
    for e in m.edges.iter().filter(|e| !touches(e)) {
        shape = shape.stroke_path(&e.path, 1.0, LineCap::Round, if e.soft { t.line } else { t.wire });
    }
    for e in m.edges.iter().filter(|e| touches(e)) {
        shape = shape.stroke_path(&e.path, 1.5, LineCap::Round, t.ink);
    }
    shape
}

/// A label in a pill, at its place. Pressing it goes to what it is.
fn pill(node: &Node, n: usize, here: bool, lit: bool, scope: Scope, t: &Theme) -> El {
    let go = node.go.clone();
    let ring = if here { t.ink } else if lit { t.near } else { t.line };
    let strong = here || lit || node.kind == Kind::Entry || (scope == Scope::Vault && node.kind == Kind::Note);
    let face = match node.kind {
        Kind::Day => Some(&icons::DAY),
        Kind::Note => Some(&icons::NOTE),
        Kind::Entry | Kind::Thought => None,
    };
    // Opaque, so the lines run in under the labels and not across them.
    let mut r = row().key(format!("map-node-{n}")).role("button").label(node.label.clone())
        .absolute(node.at[0] - node.w / 2.0, node.at[1] - NODE_H / 2.0).w(node.w).h(NODE_H).px(10.0).gap(6.0).items_center().radius(NODE_H / 2.0)
        .fill(t.page).border(if here { 2.0 } else { 1.0 }, ring).hover(t.hover).press(t.on).cursor(Cursor::Pointer).focusable(true).motion(Spring::NONE)
        .on_press_tx(move |s: &mut App, tx| s.choose(go.clone(), tx));
    if let Some(face) = face {
        r = r.child(icon(face, 12.0).color(t.muted));
    }
    r.child(text(node.label.clone()).font(theme::LABEL).color(if strong { t.ink } else { t.soft }).truncate().grow(1.0).min_w(0.0))
}

/// Which picture: this page, or the whole vault.
fn switch(scope: Scope, t: &Theme) -> El {
    let choice = |key: &str, label: &str, to: Scope| {
        let on = scope == to;
        let mut r = row().key(key.to_owned()).role("button").label(label.to_owned()).h(28.0).px(10.0).items_center().radius(4.0).hover(t.hover).press(t.on)
            .focusable(true).cursor(Cursor::Pointer).preserve_focus_on_press(true).on_press_tx(move |s: &mut App, _| s.map_scope(to));
        if on {
            r = r.fill(t.on);
        }
        r.child(text(label.to_owned()).font(theme::LABEL).color(if on { t.ink } else { t.muted }))
    };
    row().items_center().gap(2.0).padding(2.0).border(1.0, t.line).radius(6.0)
        .child(choice("map-scope-page", "This page", Scope::Page))
        .child(choice("map-scope-vault", "Whole vault", Scope::Vault))
}

/// Back to the page, the same as Escape.
fn close(t: &Theme) -> El {
    row().key("map-close").role("button").label("Back to the page").h(28.0).w(28.0).items_center().justify_center().radius(4.0).hover(t.hover).press(t.on)
        .focusable(true).cursor(Cursor::Pointer).help("Back to the page   Esc")
        .on_press_tx(|s: &mut App, tx| s.close_map(tx))
        .child(icon(&icons::CLOSE, 16.0).color(t.muted))
}
