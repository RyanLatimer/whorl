//! A picture of where thoughts lead. A page's map is its entry and the thoughts that branch from
//! it, as a tree. The vault's map is its pages, joined by the `[[wikilinks]]` between them, and by
//! their dates or folders where nothing links them. Each is laid out once, when it's opened, so
//! the picture holds still while it's looked at.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path as FsPath, PathBuf};

use rune::Path;

use crate::app::Go;
use crate::journal::{self, Journal, Page};
use crate::search;
use crate::tree::{Id, ROOT, Tree};

/// Which picture: the page that's open, or every page in the vault.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Page,
    Vault,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A paragraph of the entry.
    Entry,
    /// A thought, or what one led to.
    Thought,
    Day,
    Note,
}

/// A label in a pill, centred on `at`.
pub struct Node {
    pub label: String,
    pub kind: Kind,
    pub at: [f32; 2],
    pub w: f32,
    pub page: Page,
    /// The block, on a page's map.
    pub block: Option<Id>,
    /// What a click does.
    pub go: Go,
}

pub struct Edge {
    pub from: usize,
    pub to: usize,
    /// Joined by date or folder, not by a link written in the text.
    pub soft: bool,
    pub path: Path,
}

pub struct Map {
    pub scope: Scope,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    /// How big the picture is, margins and all.
    pub size: [f32; 2],
}

/// How tall a label is, in points.
pub const NODE_H: f32 = 28.0;
const NODE_W: f32 = 204.0;
/// Between one depth of a page's tree and the next, centre to centre.
const COLUMN: f32 = 214.0;
/// Between one row of a page's tree and the next.
const ROW: f32 = 36.0;
/// Extra room, in rows, between one paragraph and the next.
const GROUP: f32 = 0.6;
const MARGIN: f32 = 28.0;
/// The least room kept between two pills of the vault.
const GAP: f32 = 14.0;
/// How wide a row of groups of pages may get before the next row starts, and the room between groups.
const ROW_W: f32 = 1000.0;
const GROUP_GAP: f32 = 56.0;

/// A page's entry and thoughts, left to right: each paragraph is a column of its own, and every
/// thought sits one column further along from what it came from.
pub fn page(tree: &Tree, page: &Page) -> Map {
    let mut placed: Vec<(Id, usize, f32)> = vec![];
    let mut joins: Vec<(Id, Id)> = vec![];
    let mut row = 0.0;
    for (i, root) in kept(tree, ROOT).into_iter().enumerate() {
        if i > 0 {
            row += GROUP;
        }
        lay(tree, root, 0, &mut row, &mut placed, &mut joins);
    }
    let at: HashMap<Id, (usize, f32)> = placed.iter().map(|&(id, depth, y)| (id, (depth, y))).collect();
    let order = tree.order();
    let mut nodes = vec![];
    let mut index = HashMap::new();
    for (n, &id) in order.iter().enumerate() {
        let Some(&(depth, y)) = at.get(&id) else { continue };
        index.insert(id, nodes.len());
        nodes.push(Node {
            label: plain(tree[id].first_line()).unwrap_or_else(|| "Empty".into()),
            kind: if depth == 0 { Kind::Entry } else { Kind::Thought },
            at: [MARGIN + NODE_W / 2.0 + depth as f32 * COLUMN, MARGIN + NODE_H / 2.0 + y * ROW],
            w: NODE_W,
            page: page.clone(),
            block: Some(id),
            go: Go::Block(page.clone(), n, 0),
        });
    }
    let edges = joins
        .iter()
        .filter_map(|&(p, k)| {
            let (from, to) = (*index.get(&p)?, *index.get(&k)?);
            let (a, b) = (&nodes[from], &nodes[to]);
            let path = across([a.at[0] + a.w / 2.0, a.at[1]], [b.at[0] - b.w / 2.0, b.at[1]]);
            Some(Edge { from, to, soft: false, path })
        })
        .collect();
    let deepest = placed.iter().map(|p| p.1).max().unwrap_or(0) as f32;
    let lowest = placed.iter().map(|p| p.2).fold(0.0, f32::max);
    let size = [2.0 * MARGIN + NODE_W + deepest * COLUMN, 2.0 * MARGIN + NODE_H + lowest * ROW];
    Map { scope: Scope::Page, nodes, edges, size }
}

/// The children of `id` that have anything in them. A blank thought with nothing under it is
/// only there while someone types, and isn't drawn.
fn kept(tree: &Tree, id: Id) -> Vec<Id> {
    tree[id].kids.iter().copied().filter(|&k| !(tree[k].is_blank() && tree[k].kids.is_empty())).collect()
}

/// Places `id` and what came from it. A leaf takes the next row; a thought sits midway between
/// its first and last child. Returns its row.
fn lay(tree: &Tree, id: Id, depth: usize, row: &mut f32, placed: &mut Vec<(Id, usize, f32)>, joins: &mut Vec<(Id, Id)>) -> f32 {
    let kids = kept(tree, id);
    let y = if kids.is_empty() {
        let y = *row;
        *row += 1.0;
        y
    } else {
        let mut first_last = (0.0, 0.0);
        for (i, &k) in kids.iter().enumerate() {
            joins.push((id, k));
            let y = lay(tree, k, depth + 1, row, placed, joins);
            if i == 0 {
                first_last.0 = y;
            }
            first_last.1 = y;
        }
        (first_last.0 + first_last.1) / 2.0
    };
    placed.push((id, depth, y));
    y
}

/// A smooth line from one side of a pill to the other, level at both ends.
fn across(a: [f32; 2], b: [f32; 2]) -> Path {
    let mid = (a[0] + b[0]) / 2.0;
    Path::new().move_to(a).cubic_to([mid, a[1]], [mid, b[1]], b)
}

/// Every page in the vault: the days with writing, then the notes. Pages are joined where one
/// links to another with `[[...]]`, or where two link to the same thing. A page with no link at
/// all is joined to the day before it, or to the note before it in the same folder.
pub fn vault(journal: &Journal) -> Map {
    struct Item {
        page: Page,
        label: String,
        kind: Kind,
        text: String,
        folder: Option<PathBuf>,
    }
    let mut items: Vec<Item> = vec![];
    for (date, day) in &journal.days {
        items.push(Item { page: Page::Day(*date), label: date.strftime("%a %-d %b").to_string(), kind: Kind::Day, text: day.blocks.join("\n"), folder: None });
    }
    for (path, note) in &journal.notes {
        let text = format!("{}\n{}", note.title, note.text.blocks.join("\n"));
        items.push(Item { page: Page::Note(path.clone()), label: note.name().to_owned(), kind: Kind::Note, text, folder: path.parent().map(FsPath::to_owned) });
    }
    if items.is_empty() {
        return Map { scope: Scope::Vault, nodes: vec![], edges: vec![], size: [2.0 * MARGIN; 2] };
    }

    // What a link can name: a note by its title or file, or a day by its date. Notes come first.
    let mut names: HashMap<String, usize> = HashMap::new();
    for (i, item) in items.iter().enumerate().filter(|(_, it)| it.kind == Kind::Note) {
        if let Page::Note(path) = &item.page {
            names.entry(search::fold(&item.label)).or_insert(i);
            if let Some(stem) = path.file_stem() {
                names.entry(search::fold(&stem.to_string_lossy())).or_insert(i);
            }
        }
    }
    for (i, item) in items.iter().enumerate() {
        if let Page::Day(date) = item.page {
            names.entry(search::fold(&journal::long(date))).or_insert(i);
            names.entry(date.to_string()).or_insert(i);
        }
    }
    let resolve = |target: &str| {
        names.get(&search::fold(target)).copied().or_else(|| {
            let date = journal::named(target)?;
            names.get(&date.to_string()).copied()
        })
    };

    let mut hard: BTreeSet<(usize, usize)> = BTreeSet::new();
    let mut topics: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
    for (i, item) in items.iter().enumerate() {
        for target in wikilinks(&item.text) {
            match resolve(target) {
                Some(j) if j != i => {
                    hard.insert((i.min(j), i.max(j)));
                }
                Some(_) => {}
                // Nothing of that name, so pages that name it alike are joined through it.
                None => {
                    topics.entry(search::fold(target)).or_default().insert(i);
                }
            }
        }
    }
    for pages in topics.values() {
        let pages: Vec<usize> = pages.iter().copied().collect();
        for (n, &a) in pages.iter().enumerate() {
            for &b in &pages[n + 1..] {
                hard.insert((a.min(b), a.max(b)));
            }
        }
    }

    let mut linked = vec![false; items.len()];
    for &(a, b) in &hard {
        linked[a] = true;
        linked[b] = true;
    }
    let mut soft: Vec<(usize, usize)> = vec![];
    let mut last_day: Option<usize> = None;
    let mut last_in: HashMap<Option<PathBuf>, usize> = HashMap::new();
    for (i, item) in items.iter().enumerate() {
        let before = match item.kind {
            Kind::Day => last_day.replace(i),
            _ => last_in.insert(item.folder.clone(), i),
        };
        if let Some(before) = before.filter(|_| !linked[i]) {
            soft.push((before, i));
        }
    }

    let widths: Vec<f32> = items.iter().map(|it| width_of(&it.label)).collect();
    let mut springs: Vec<(usize, usize, f32)> = hard.iter().map(|&(a, b)| (a, b, 1.0)).collect();
    springs.extend(soft.iter().map(|&(a, b)| (a, b, 0.3)));
    let (at, size) = pack(&widths, &springs);

    let edges = hard.iter().map(|&(a, b)| (a, b, false)).chain(soft.iter().map(|&(a, b)| (a, b, true)))
        .map(|(a, b, soft)| Edge { from: a, to: b, soft, path: bow(at[a], at[b]) })
        .collect();
    let nodes = items.into_iter().enumerate().map(|(i, it)| Node { label: it.label, kind: it.kind, at: at[i], w: widths[i], go: Go::Open(it.page.clone()), page: it.page, block: None }).collect();
    Map { scope: Scope::Vault, nodes, edges, size }
}

/// Pages joined to one another are laid out together, each group on its own, and the groups are
/// set out in rows, the biggest first. So nothing that isn't linked drifts off, and the picture
/// comes out the same every time.
/// One connected group: its nodes, their places from its own top left, and its size.
type Group = (Vec<usize>, Vec<[f32; 2]>, [f32; 2]);

fn pack(widths: &[f32], springs: &[(usize, usize, f32)]) -> (Vec<[f32; 2]>, [f32; 2]) {
    let n = widths.len();
    let mut near = vec![vec![]; n];
    for &(a, b, _) in springs {
        near[a].push(b);
        near[b].push(a);
    }
    let mut seen = vec![false; n];
    let mut groups: Vec<Vec<usize>> = vec![];
    for start in 0..n {
        if seen[start] {
            continue;
        }
        seen[start] = true;
        let mut members = vec![start];
        let mut cursor = 0;
        while cursor < members.len() {
            let p = members[cursor];
            cursor += 1;
            for &q in &near[p] {
                if !seen[q] {
                    seen[q] = true;
                    members.push(q);
                }
            }
        }
        members.sort();
        groups.push(members);
    }
    // Each group is laid out from its own top left corner, so its size is known.
    let mut laid: Vec<Group> = groups
        .into_iter()
        .map(|members| {
            let local: HashMap<usize, usize> = members.iter().enumerate().map(|(i, &p)| (p, i)).collect();
            let w: Vec<f32> = members.iter().map(|&p| widths[p]).collect();
            let s: Vec<(usize, usize, f32)> = springs.iter().filter_map(|&(a, b, k)| Some((*local.get(&a)?, *local.get(&b)?, k))).collect();
            let mut at = settle(&w, &s);
            let (mut least, mut most) = ([f32::MAX; 2], [f32::MIN; 2]);
            for (p, w) in at.iter().zip(&w) {
                least = [least[0].min(p[0] - w / 2.0), least[1].min(p[1] - NODE_H / 2.0)];
                most = [most[0].max(p[0] + w / 2.0), most[1].max(p[1] + NODE_H / 2.0)];
            }
            for p in &mut at {
                *p = [p[0] - least[0], p[1] - least[1]];
            }
            (members, at, [most[0] - least[0], most[1] - least[1]])
        })
        .collect();
    laid.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then(a.0[0].cmp(&b.0[0])));

    let mut out = vec![[0.0f32; 2]; n];
    let (mut x, mut y, mut row, mut wide) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    for (members, at, size) in &laid {
        if x > 0.0 && x + size[0] > ROW_W {
            x = 0.0;
            y += row + GROUP_GAP;
            row = 0.0;
        }
        for (&p, c) in members.iter().zip(at) {
            out[p] = [c[0] + x + MARGIN, c[1] + y + MARGIN];
        }
        x += size[0] + GROUP_GAP;
        row = row.max(size[1]);
        wide = wide.max(x - GROUP_GAP);
    }
    (out, [wide + 2.0 * MARGIN, y + row + 2.0 * MARGIN])
}

/// A gentle bow between two pages, so lines that run near each other don't lie on top.
fn bow(a: [f32; 2], b: [f32; 2]) -> Path {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len = (dx * dx + dy * dy).sqrt().max(1.0);
    let (nx, ny) = (-dy / len * len * 0.08, dx / len * len * 0.08);
    let (c1, c2) = ([a[0] + dx / 3.0 + nx, a[1] + dy / 3.0 + ny], [a[0] + 2.0 * dx / 3.0 + nx, a[1] + 2.0 * dy / 3.0 + ny]);
    Path::new().move_to(a).cubic_to(c1, c2, b)
}

/// About as wide as a label is, between a small pill and a long one.
fn width_of(label: &str) -> f32 {
    (label.chars().count() as f32 * 7.4 + 60.0).clamp(112.0, NODE_W)
}

/// Pulls linked pages together and pushes the rest apart, then moves apart any that still touch.
/// It starts from a spiral, so the same vault always comes out the same, and it works less hard
/// the bigger the vault is, so opening it stays quick.
fn settle(widths: &[f32], springs: &[(usize, usize, f32)]) -> Vec<[f32; 2]> {
    const IDEAL: f32 = 132.0;
    // Repulsion falls off slowly, so this is what keeps a group from spreading out for ever.
    const GRAVITY: f32 = 2.4;
    let n = widths.len();
    let mut at: Vec<[f32; 2]> = (0..n)
        .map(|i| {
            let r = IDEAL * 0.55 * (i as f32 + 1.0).sqrt();
            let a = i as f32 * 2.399_963;
            [r * a.cos(), r * a.sin()]
        })
        .collect();
    let rounds = (3_000_000 / (n * n).max(1)).clamp(40, 300);
    for round in 0..rounds {
        let heat = IDEAL * 0.6 * (1.0 - round as f32 / rounds as f32) + 0.5;
        let mut push = vec![[0.0f32; 2]; n];
        for i in 0..n {
            for j in i + 1..n {
                let (dx, dy) = (at[i][0] - at[j][0], at[i][1] - at[j][1]);
                let dist = (dx * dx + dy * dy).sqrt().max(0.5);
                let f = IDEAL * IDEAL / dist / dist;
                push[i][0] += dx * f;
                push[i][1] += dy * f;
                push[j][0] -= dx * f;
                push[j][1] -= dy * f;
            }
        }
        for &(a, b, w) in springs {
            let (dx, dy) = (at[a][0] - at[b][0], at[a][1] - at[b][1]);
            let dist = (dx * dx + dy * dy).sqrt().max(0.5);
            let f = dist * w / IDEAL;
            push[a][0] -= dx * f;
            push[a][1] -= dy * f;
            push[b][0] += dx * f;
            push[b][1] += dy * f;
        }
        // A pull back to the middle, or pages that don't link drift off for ever.
        for (p, d) in at.iter().zip(push.iter_mut()) {
            d[0] -= p[0] * GRAVITY;
            d[1] -= p[1] * GRAVITY;
        }
        for (p, d) in at.iter_mut().zip(&push) {
            let len = (d[0] * d[0] + d[1] * d[1]).sqrt();
            if len > 0.0 {
                let step = len.min(heat) / len;
                p[0] += d[0] * step;
                p[1] += d[1] * step;
            }
        }
    }
    for _ in 0..200 {
        let mut moved = false;
        for i in 0..n {
            for j in i + 1..n {
                let dx = at[j][0] - at[i][0];
                let dy = at[j][1] - at[i][1];
                let ox = (widths[i] + widths[j]) / 2.0 + GAP - dx.abs();
                let oy = NODE_H + GAP / 2.0 - dy.abs();
                if ox <= 0.0 || oy <= 0.0 {
                    continue;
                }
                moved = true;
                if ox < oy {
                    let s = if dx >= 0.0 { 1.0 } else { -1.0 };
                    at[i][0] -= s * ox / 2.0;
                    at[j][0] += s * ox / 2.0;
                } else {
                    let s = if dy >= 0.0 { 1.0 } else { -1.0 };
                    at[i][1] -= s * oy / 2.0;
                    at[j][1] += s * oy / 2.0;
                }
            }
        }
        if !moved {
            break;
        }
    }
    at
}

/// The targets of the `[[wikilinks]]` in `text`. `[[Name|shown]]` and `[[Name#heading]]` name
/// `Name`. A link that runs over a line break isn't one.
pub fn wikilinks(text: &str) -> Vec<&str> {
    let mut out = vec![];
    let mut rest = text;
    while let Some(start) = rest.find("[[") {
        let after = &rest[start + 2..];
        let Some(end) = after.find("]]") else { break };
        let inner = &after[..end];
        if !inner.contains('\n') {
            let target = inner.split(['|', '#']).next().unwrap_or_default().trim();
            if !target.is_empty() {
                out.push(target);
            }
        }
        rest = &after[end + 2..];
    }
    out
}

/// A line of a thought with its marks taken out, for a label. None when there are no words.
fn plain(line: &str) -> Option<String> {
    let line = line.trim().trim_start_matches(['#', '>', '-', '*', '+', ' ']);
    let text: String = line.replace("<u>", "").replace("</u>", "").chars().filter(|c| !"*~`".contains(*c)).collect();
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    (!text.is_empty()).then_some(text)
}
