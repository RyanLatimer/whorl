//! The app's state and everything that changes it.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use jiff::civil::Date;
use rune::{Block, CloseResponse, Key, KeyEvent, Mark, TextEdit, Tx, prefs::Prefs};

use crate::journal::{self, Day, Journal};
use crate::tree::{Id, ROOT, Tree, blank};
use crate::{layout, theme, typing};

const AUTOSAVE: f64 = 0.6;
const TOAST: f64 = 6.0;
/// Typing without a pause this long undoes as one step.
const PAUSE: f64 = 0.8;
const STEPS: usize = 500;
/// How long the name of the day takes to settle, and how often it changes on the way.
const NOISE: f64 = 0.6;
const NOISE_STEP: f64 = 0.055;

/// What's open: a day of the journal, or a file from somewhere else.
#[derive(Clone, Debug, PartialEq)]
pub enum Page {
    Day(Date),
    File(PathBuf),
}

/// The writing as it stood, and where the caret was.
#[derive(Clone)]
struct Snap {
    tree: Tree,
    me: Option<Id>,
}

#[derive(Default)]
struct History {
    undo: Vec<Snap>,
    redo: Vec<Snap>,
    /// The block being typed in, and when its last letter landed.
    run: Option<(Id, f64)>,
}

#[derive(Clone)]
pub enum Act {
    Undo,
    /// The file changed on disk: keep what's here, or take what's there.
    Conflict,
}

pub struct Toast {
    pub text: String,
    pub act: Option<Act>,
    until: Option<f64>,
}

pub struct Palette {
    pub query: TextEdit,
    pub at: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    Today,
    Fold,
    Sidebar,
    Dark,
    Folder,
    Reveal,
    Keys,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Go {
    Day(Date),
    Block(Date, usize),
    Run(Command),
}

pub struct App {
    pub journal: Journal,
    pub page: Page,
    pub tree: Tree,
    /// The block with the caret in it. Its chain is lit and open.
    pub me: Option<Id>,
    /// Thoughts rest as one line. Off, everything is in full.
    pub fold: bool,
    pub sidebar: bool,
    /// `None` follows the system.
    pub dark: Option<bool>,
    pub zoom: f32,
    pub palette: Option<Palette>,
    pub keys: bool,
    pub toast: Option<Toast>,
    pub dirty: bool,
    last: Snap,
    history: History,
    /// What the file held when it was last read or written here. `None` when there wasn't one.
    disk: Option<String>,
    save_at: Option<f64>,
    /// The page's scroll offset, and whether it was drawn dark, kept by the view.
    pub scroll: Rc<Cell<f32>>,
    pub drawn_dark: Rc<Cell<bool>>,
    /// How wide the page is, and how far along it's scrolled.
    pub seen: Rc<Cell<(f32, f32)>>,
    /// Where each paragraph ends on the page.
    pub tops: Rc<RefCell<Vec<(Id, f32)>>>,
    pub thumb: rune::Live<[f32; 2]>,
    pub across: rune::Live<[f32; 2]>,
    /// How much the scroll bars show. They fade once the page is still.
    pub bars: rune::Live<f32>,
    /// The pointer moved since the last letter. The round buttons keep out of the way of typing.
    pub hands: bool,
    /// Whether the last page turn went forward, so the pages slide the right way.
    pub later: bool,
    /// The name of the day as it shows, and when it started to settle out of noise.
    pub title: rune::LiveText,
    pub noise: Option<f64>,
    /// Where the pointer is over the dots behind the name.
    pub pointer: rune::Live<[f32; 2]>,
    /// 1 once the big name has scrolled away, so the bar shows it instead.
    pub named: rune::Live<f32>,
    /// The system asks for less motion.
    pub still: Rc<Cell<bool>>,
    /// Nothing's been added since the page opened, so it came in whole.
    pub whole: bool,
    /// Changes when the list of days does, so it's only rebuilt then.
    pub listed: u64,
    prefs: Prefs,
    scratch: TextEdit,
}

impl App {
    pub fn new(prefs: Prefs, folder: PathBuf) -> App {
        let tree = Tree::default();
        App {
            journal: Journal::open(folder),
            page: Page::Day(journal::today()),
            last: Snap { tree: tree.clone(), me: None },
            tree,
            me: None,
            fold: prefs.get("fold").unwrap_or(true),
            sidebar: prefs.get("sidebar").unwrap_or(true),
            dark: prefs.get("dark"),
            zoom: prefs.get("zoom").unwrap_or(1.0),
            palette: None,
            keys: false,
            toast: None,
            dirty: false,
            history: History::default(),
            disk: None,
            save_at: None,
            scroll: Rc::default(),
            drawn_dark: Rc::default(),
            seen: Rc::new(Cell::new((1000.0, 0.0))),
            tops: Rc::default(),
            thumb: rune::Live::new([0.0, 0.0]),
            across: rune::Live::new([0.0, 0.0]),
            bars: rune::Live::new(0.0),
            hands: true,
            later: true,
            title: rune::LiveText::new(""),
            noise: None,
            pointer: rune::Live::new(crate::view::AWAY),
            named: rune::Live::new(0.0),
            still: Rc::default(),
            whole: true,
            listed: 0,
            prefs,
            scratch: TextEdit::default(),
        }
    }

    /// Opens on today, ready to type, or on the file named on the command line.
    pub fn launch(prefs: Prefs, file: Option<PathBuf>) -> App {
        let folder = std::env::var_os("WHORL_DIR").map(PathBuf::from).or_else(|| prefs.get("folder")).unwrap_or_else(journal::default_folder);
        let mut app = App::new(prefs, folder);
        let page = match file {
            Some(f) => app.page_of(&f),
            None => Page::Day(journal::today()),
        };
        app.load(page);
        app
    }

    // ---- fields ----

    pub fn field(&mut self, id: Id) -> &mut TextEdit {
        if self.tree.has(id) { self.tree.body(id).expect("it's there") } else { &mut self.scratch }
    }

    pub fn query(&mut self) -> &mut TextEdit {
        self.palette.as_mut().map_or(&mut self.scratch, |p| &mut p.query)
    }

    /// Whether a block is shown in full.
    pub fn is_open(&self, id: Id) -> bool {
        if !self.fold || self.tree.is_paragraph(id) || self.tree[id].is_blank() {
            return true;
        }
        self.me.is_some_and(|me| self.tree[id].parent == me || self.tree.chain(me).contains(&id))
    }

    // ---- where you are ----

    /// Moves the caret's home to `id`. A block left empty behind it was only somewhere to type.
    fn settle_on(&mut self, id: Option<Id>) {
        let was = std::mem::replace(&mut self.me, id);
        if let Some(old) = was.filter(|&o| Some(o) != id && self.tree.has(o) && self.tree.is_stray(o)) {
            self.tree.remove(old);
            self.last.tree = self.tree.clone();
        }
        self.last.me = self.me;
    }

    /// Slides along so that what `id` led to can be seen.
    fn show_led(&self, id: Id, tx: &mut Tx) {
        let (w, x) = self.seen.get();
        if !self.tree[id].kids.is_empty()
            && let Some(to) = layout::along(w, x, self.tree.chain(id).len() - 1)
        {
            tx.scroll_to("across", to, 0.0);
        }
    }

    /// Keeps the caret's place with the last step, so undoing what comes next returns to it.
    pub fn caret_moved(&mut self) {
        if let Some(id) = self.me.filter(|&id| self.tree.has(id))
            && self.tree[id].body.text.len() == self.last.tree.body(id).map_or(0, |b| b.text.len())
        {
            let (anchor, focus) = (self.tree[id].body.anchor, self.tree[id].body.focus);
            if let Some(b) = self.last.tree.body(id) {
                b.set_selection(anchor, focus);
            }
        }
    }

    /// The field for `id` has just taken the caret, by a press or Tab.
    pub fn entered(&mut self, id: Id, tx: &mut Tx) {
        if self.me != Some(id) && self.tree.has(id) {
            // What was pressed stays under the pointer while the rest makes room.
            tx.keep_on_screen(block_key(id));
            self.settle_on(Some(id));
            self.show_led(id, tx);
        }
    }

    /// Puts the caret in `id`, at `at` or wherever it last was.
    pub fn focus(&mut self, id: Id, at: Option<usize>, tx: &mut Tx) {
        if !self.tree.has(id) || id == ROOT {
            return;
        }
        self.settle_on(Some(id));
        if let Some(at) = at {
            self.field(id).set_caret(at);
        }
        self.caret_moved();
        tx.focus_when_shown(field_key(id), false);
        tx.scroll_into_view(block_key(id));
        self.show_led(id, tx);
    }

    /// Opens a folded thought where it is.
    pub fn press(&mut self, id: Id, tx: &mut Tx) {
        tx.keep_on_screen(block_key(id));
        self.settle_on(Some(id));
        self.field(id).set_caret(usize::MAX);
        self.caret_moved();
        tx.focus_when_shown(field_key(id), false);
        self.show_led(id, tx);
    }

    pub fn let_go(&mut self, tx: &mut Tx) {
        if let Some(me) = self.me {
            tx.keep_on_screen(block_key(me));
        }
        self.settle_on(None);
        tx.blur();
    }

    /// A fresh paragraph at the end of the entry, or the empty one already there.
    pub fn carry_on(&mut self, tx: &mut Tx) {
        self.whole = false;
        let last = *self.tree.paragraphs().last().expect("a day always has a paragraph");
        let id = if self.tree[last].is_blank() && self.tree[last].kids.is_empty() { last } else { self.tree.add(ROOT, usize::MAX, blank()) };
        self.focus(id, Some(0), tx);
    }

    // ---- changes ----

    /// Records what just happened as one undo step.
    fn step(&mut self, tx: &mut Tx) {
        self.history.run = None;
        self.record(tx);
    }

    fn record(&mut self, tx: &mut Tx) {
        self.whole = false;
        let now = Snap { tree: self.tree.clone(), me: self.me };
        self.history.undo.push(std::mem::replace(&mut self.last, now));
        if self.history.undo.len() > STEPS {
            self.history.undo.remove(0);
        }
        self.history.redo.clear();
        self.touched(tx);
    }

    /// Letters went into `id`. A run of them undoes together.
    pub fn typed(&mut self, id: Id, tx: &mut Tx) {
        if let Some(last) = self.tree.has(id).then(|| self.tree.settle(id)).flatten() {
            self.step(tx);
            return self.focus(last, None, tx);
        }
        self.hands = false;
        let now = tx.clock();
        if self.history.run.is_some_and(|(run, t)| run == id && now - t < PAUSE) {
            self.last = Snap { tree: self.tree.clone(), me: self.me };
            self.touched(tx);
        } else {
            self.record(tx);
        }
        self.history.run = Some((id, now));
    }

    fn touched(&mut self, tx: &mut Tx) {
        self.dirty = true;
        if matches!(&self.toast, Some(Toast { act: Some(Act::Undo) | None, .. })) {
            self.toast = None;
        }
        let due = tx.clock() + AUTOSAVE;
        self.save_at = Some(due);
        tx.wake_at(due);
    }

    pub fn undo(&mut self, redo: bool, tx: &mut Tx) {
        let from = if redo { &mut self.history.redo } else { &mut self.history.undo };
        let Some(snap) = from.pop() else { return };
        let now = std::mem::replace(&mut self.last, snap.clone());
        if redo { self.history.undo.push(now) } else { self.history.redo.push(now) }
        self.history.run = None;
        self.whole = false;
        self.tree = snap.tree;
        self.me = snap.me.filter(|&id| self.tree.has(id));
        for id in self.tree.order() {
            self.field(id).focused = false;
        }
        self.touched(tx);
        match self.me {
            Some(id) => self.focus(id, None, tx),
            None => tx.blur(),
        }
    }

    /// A new thought that `id` led to.
    pub fn led_to(&mut self, id: Id, tx: &mut Tx) {
        if self.tree[id].is_blank() {
            return;
        }
        let new = self.tree.add(id, usize::MAX, blank());
        self.me = Some(new);
        self.step(tx);
        self.focus(new, Some(0), tx);
    }

    /// A new block after `id`: the next paragraph, or another thought beside it.
    pub fn beside(&mut self, id: Id, tx: &mut Tx) {
        if self.tree[id].is_blank() && self.tree[id].kids.is_empty() {
            return;
        }
        let (parent, at) = (self.tree[id].parent, self.tree.place(id) + 1);
        let new = self.tree.add(parent, at, blank());
        self.me = Some(new);
        self.step(tx);
        self.focus(new, Some(0), tx);
    }

    pub fn delete(&mut self, id: Id, tx: &mut Tx) {
        let under = self.tree.under(id).len();
        let next = self.tree.after(id).or_else(|| self.tree.before(id)).or_else(|| Some(self.tree[id].parent).filter(|&p| p != ROOT));
        let paragraph = self.tree.is_paragraph(id);
        let empty = self.tree[id].is_blank() && under == 0;
        self.tree.remove(id);
        let next = next.unwrap_or(self.tree.paragraphs()[0]);
        self.me = Some(next);
        self.step(tx);
        self.focus(next, Some(usize::MAX), tx);
        if empty {
            return;
        }
        let what = if paragraph { "paragraph" } else { "thought" };
        let text = match under {
            0 => format!("Deleted a {what}."),
            1 => format!("Deleted a {what} and the thought it led to."),
            n => format!("Deleted a {what} and the {n} thoughts it led to."),
        };
        self.toast = Some(Toast { text, act: Some(Act::Undo), until: None });
    }

    /// Enter: on to the next block.
    fn enter(&mut self, id: Id, tx: &mut Tx) -> bool {
        let body = &self.tree[id].body;
        let empty_line = body.text[body.line_range(body.line_of_byte(body.focus))].trim().is_empty();
        match body.active_block() {
            Block::Code => return false,
            Block::Numbered(_) if !empty_line => return false,
            _ => {}
        }
        if self.tree[id].is_blank() && self.tree[id].kids.is_empty() {
            // Nothing more to add here, so step back out.
            if self.tree.outdent(id) {
                self.step(tx);
                self.focus(id, Some(0), tx);
            }
            return true;
        }
        let new = if body.range() == (0, 0) && !body.text.is_empty() {
            let (parent, at) = (self.tree[id].parent, self.tree.place(id));
            self.tree.add(parent, at, blank())
        } else {
            self.tree.split(id)
        };
        self.me = Some(new);
        self.step(tx);
        self.focus(new, Some(0), tx);
        true
    }

    /// Backspace at the very start of a block.
    fn backspace(&mut self, id: Id, tx: &mut Tx) -> bool {
        let body = &self.tree[id].body;
        if body.range() != (0, 0) || body.active_block() != Block::Paragraph {
            return false;
        }
        if self.tree[id].is_blank() && self.tree[id].kids.is_empty() {
            let parent = self.tree[id].parent;
            let Some(to) = self.tree.before(id).or((parent != ROOT).then_some(parent)) else { return true };
            self.tree.remove(id);
            self.me = Some(to);
            self.step(tx);
            self.focus(to, Some(usize::MAX), tx);
        } else if let Some(into) = self.tree.join(id) {
            self.me = Some(into);
            self.step(tx);
            self.focus(into, None, tx);
        }
        true
    }

    fn moved(&mut self, id: Id, did: bool, tx: &mut Tx) -> bool {
        if did {
            self.step(tx);
            self.focus(id, None, tx);
        }
        true
    }

    /// A key in block `id`, before the editor sees it. True when it's been dealt with.
    pub fn key(&mut self, id: Id, ev: &KeyEvent, tx: &mut Tx) -> bool {
        if !self.tree.has(id) || self.tree[id].body.is_composing() {
            return false;
        }
        let m = ev.mods;
        let plain = !m.shift && !m.cmd && !m.ctrl && !m.alt && !m.logo;
        let is_blank = self.tree[id].is_blank() && self.tree[id].kids.is_empty();
        let (a, b) = self.tree[id].body.range();
        let len = self.tree[id].body.text.len();
        let field = field_key(id);
        match &ev.key {
            Key::Enter if plain || m.cmd => return self.enter_or_format(id, ev, tx),
            Key::Tab if plain => {
                if !is_blank {
                    self.led_to(id, tx);
                    return true;
                }
                let did = self.tree.indent(id);
                return self.moved(id, did, tx);
            }
            Key::Tab if m.shift => {
                let parent = self.tree[id].parent;
                if is_blank {
                    let did = self.tree.outdent(id);
                    return self.moved(id, did, tx);
                }
                if parent != ROOT {
                    self.focus(parent, Some(usize::MAX), tx);
                }
                return true;
            }
            Key::Backspace if plain => return self.backspace(id, tx),
            Key::Backspace if m.cmd && m.shift => {
                self.delete(id, tx);
                return true;
            }
            Key::Up | Key::Down | Key::Left | Key::Right if m.alt && !m.cmd && !m.shift => {
                let did = match ev.key {
                    Key::Up => self.tree.nudge(id, false),
                    Key::Down => self.tree.nudge(id, true),
                    Key::Left => self.tree.outdent(id),
                    _ => self.tree.indent(id),
                };
                return self.moved(id, did, tx);
            }
            // Off the edge of one block and on to the next, the way the page looks.
            Key::Up if plain && tx.input_at_visual_edge(&field, true) == Some(true) => {
                if let Some(to) = self.above(id) {
                    self.focus(to, Some(usize::MAX), tx);
                }
                return true;
            }
            Key::Down if plain && tx.input_at_visual_edge(&field, false) == Some(true) => {
                if let Some(to) = self.below(id) {
                    self.focus(to, Some(0), tx);
                }
                return true;
            }
            Key::Left if plain && (a, b) == (0, 0) => {
                let parent = self.tree[id].parent;
                if parent != ROOT {
                    self.focus(parent, Some(usize::MAX), tx);
                }
                return true;
            }
            Key::Right if plain && (a, b) == (len, len) => {
                if let Some(&to) = self.tree[id].kids.first() {
                    self.focus(to, Some(0), tx);
                }
                return true;
            }
            // A dash starts a thought, as it does in the file.
            Key::Text(t) if t == " " && self.tree[id].body.text == "-" && self.tree[id].kids.is_empty() => {
                self.field(id).set_selection(0, 1);
                self.field(id).insert("");
                let did = self.tree.is_paragraph(id) && self.tree.indent(id);
                return self.moved(id, did, tx);
            }
            _ => {}
        }
        self.format_key(id, ev, tx)
    }

    fn enter_or_format(&mut self, id: Id, ev: &KeyEvent, tx: &mut Tx) -> bool {
        self.format_key(id, ev, tx) || self.enter(id, tx)
    }

    fn format_key(&mut self, id: Id, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let mut raw = None;
        let Some(body) = self.tree.body(id) else { return false };
        let done = typing::key(body, ev, &mut |e| raw = Some(e.clone()));
        if done {
            // What was typed is one step and what it turned into is the next.
            if let Some(raw) = raw {
                let made = std::mem::replace(self.field(id), raw);
                self.typed(id, tx);
                *self.field(id) = made;
            }
            self.step(tx);
        }
        done
    }

    /// The block drawn above `id` in its column: what came before it, even from another thought.
    fn above(&self, id: Id) -> Option<Id> {
        self.in_column(id).1
    }

    fn below(&self, id: Id) -> Option<Id> {
        self.in_column(id).2
    }

    fn in_column(&self, id: Id) -> (usize, Option<Id>, Option<Id>) {
        let depth = self.tree.chain(id).len();
        let column: Vec<Id> = self.tree.order().into_iter().filter(|&k| self.tree.chain(k).len() == depth).collect();
        let at = column.iter().position(|&k| k == id).unwrap_or(0);
        (at, at.checked_sub(1).map(|n| column[n]), column.get(at + 1).copied())
    }

    pub fn mark(&mut self, mark: Mark, tx: &mut Tx) {
        if let Some(id) = self.me {
            let picked = self.tree[id].body.anchor != self.tree[id].body.focus;
            self.field(id).toggle_mark(mark);
            if picked {
                self.step(tx);
            }
        }
    }

    /// An address pasted over some words links them.
    pub fn paste(&mut self, id: Id, text: &str, tx: &mut Tx) -> bool {
        let url = text.trim();
        let is_url = (url.starts_with("https://") || url.starts_with("http://")) && !url.contains(char::is_whitespace);
        let body = self.field(id);
        if !is_url || body.anchor == body.focus || body.selected().contains('\n') {
            return false;
        }
        body.set_link(Some(url));
        self.step(tx);
        true
    }

    // ---- days and files ----

    fn page_of(&self, path: &Path) -> Page {
        let path = std::path::absolute(path).unwrap_or(path.to_owned());
        let date = path.file_stem().and_then(|s| s.to_str()?.parse().ok());
        match date.filter(|_| path.parent() == Some(&self.journal.folder)) {
            Some(date) => Page::Day(date),
            None => Page::File(path),
        }
    }

    pub fn path(&self) -> PathBuf {
        match &self.page {
            Page::Day(d) => self.journal.path(*d),
            Page::File(p) => p.clone(),
        }
    }

    fn load(&mut self, page: Page) -> bool {
        let before = std::mem::replace(&mut self.page, page);
        let source = match std::fs::read_to_string(self.path()) {
            Ok(s) => Some(s),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => {
                self.say(format!("Couldn’t open {}: {e}.", self.path().display()));
                self.page = before;
                return false;
            }
        };
        self.tree = source.as_deref().map_or_else(Tree::default, Tree::parse);
        self.disk = source;
        // An old file is read as thoughts, but stays as it was. Changes go to a copy.
        if let Page::File(p) = &self.page
            && self.disk.as_deref().is_some_and(crate::tree::is_strands)
        {
            let name = format!("{} (thoughts).whorl", p.file_stem().unwrap_or_default().to_string_lossy());
            let copy = p.with_file_name(name);
            if copy.exists() {
                return self.load(Page::File(copy));
            }
            self.page = Page::File(copy);
            self.disk = None;
        }
        self.me = None;
        self.last = Snap { tree: self.tree.clone(), me: None };
        self.history = History::default();
        (self.dirty, self.save_at) = (false, None);
        true
    }

    /// Opens a page. Today opens ready to carry on; any other day opens to be read.
    pub fn go(&mut self, page: Page, tx: &mut Tx) {
        if page == self.page && !self.dirty {
            return self.arrive(tx);
        }
        self.settle_on(None);
        if !self.save() {
            return;
        }
        let from = self.page.clone();
        if self.load(page) {
            self.later = match (&from, &self.page) {
                (Page::Day(a), Page::Day(b)) => a < b,
                _ => true,
            };
            self.toast = None;
            self.seen.set((self.seen.get().0, 0.0));
            self.scroll.set(0.0);
            self.named.set(0.0);
            self.start_noise(tx);
            self.arrive(tx);
        }
    }

    /// The name of the day settles out of noise, as headings do on ryanlatimer.dev.
    pub fn start_noise(&mut self, tx: &mut Tx) {
        if !self.still.get() {
            self.noise = Some(tx.clock());
            self.title.set(settling(&self.name(), 0.0, 0));
            tx.wake_at(tx.clock() + NOISE_STEP);
        }
    }

    pub fn arrive(&mut self, tx: &mut Tx) {
        if self.page == Page::Day(journal::today()) || self.tree.is_blank() {
            self.carry_on(tx);
        } else {
            tx.blur();
        }
        self.whole = true;
        tx.set_title(format!("{} – Whorl", self.name()));
    }

    pub fn name(&self) -> String {
        match &self.page {
            Page::Day(d) => journal::name(*d),
            Page::File(p) => p.file_stem().unwrap_or_default().to_string_lossy().into_owned(),
        }
    }

    pub fn turn(&mut self, later: bool, tx: &mut Tx) {
        let Page::Day(date) = self.page else { return self.go(Page::Day(journal::today()), tx) };
        if let Some(to) = self.journal.beside(date, later) {
            self.go(Page::Day(to), tx);
        }
    }

    /// Writes the page to its file. False when it isn't safely on disk.
    pub fn save(&mut self) -> bool {
        self.save_at = None;
        if !self.dirty {
            return true;
        }
        let (path, source) = (self.path(), self.tree.source());
        let found = match std::fs::read_to_string(&path) {
            Ok(s) => Some(s),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => {
                self.say(format!("Couldn’t save {}: {e}.", path.display()));
                return false;
            }
        };
        // Someone else wrote to the file since: ask before writing over them.
        if found.is_some() && found != self.disk && found.as_deref() != Some(&source) {
            let text = "This page was changed by another program, so your latest changes aren’t saved.".into();
            self.toast = Some(Toast { text, act: Some(Act::Conflict), until: None });
            return false;
        }
        let done = match (source.is_empty(), &found) {
            // Nothing written, so no file to clutter the folder.
            (true, None) => Ok(()),
            (true, Some(_)) if matches!(self.page, Page::Day(_)) => std::fs::remove_file(&path),
            _ => journal::write_whole(&path, &source),
        };
        if let Err(e) = done {
            self.say(format!("Couldn’t save {}: {e}.", path.display()));
            return false;
        }
        if let Page::Day(d) = self.page {
            if source.is_empty() {
                self.journal.days.remove(&d);
            } else {
                self.journal.days.insert(d, Day::of(&self.tree));
            }
            self.listed += 1;
        }
        self.disk = Some(source).filter(|s| !s.is_empty() || matches!(self.page, Page::File(_)));
        self.dirty = false;
        true
    }

    pub fn act(&mut self, keep: bool, tx: &mut Tx) {
        match self.toast.take().and_then(|t| t.act) {
            Some(Act::Undo) => self.undo(false, tx),
            Some(Act::Conflict) if keep => {
                self.disk = std::fs::read_to_string(self.path()).ok();
                self.save();
            }
            Some(Act::Conflict) => {
                self.load(self.page.clone());
                self.arrive(tx);
            }
            None => {}
        }
    }

    fn say(&mut self, text: String) {
        self.toast = Some(Toast { text, act: None, until: None });
    }

    // ---- everything else ----

    pub fn open_palette(&mut self, tx: &mut Tx) {
        self.save();
        self.keys = false;
        self.palette = Some(Palette { query: TextEdit::default(), at: 0 });
        tx.focus_when_shown("query", false);
    }

    pub fn close_palette(&mut self, tx: &mut Tx) {
        self.palette = None;
        if let Some(me) = self.me {
            tx.focus_when_shown(field_key(me), false);
        }
    }

    /// What the palette offers for what's typed in it.
    pub fn offers(&self) -> Vec<Go> {
        let Some(p) = &self.palette else { return vec![] };
        let q = p.query.text.trim().to_lowercase();
        let commands = [Command::Today, Command::Fold, Command::Sidebar, Command::Dark, Command::Keys, Command::Folder, Command::Reveal];
        if q.is_empty() {
            let recent = self.journal.days.keys().rev().filter(|&&d| self.page != Page::Day(d)).take(5);
            return recent.map(|&d| Go::Day(d)).chain(commands.map(Go::Run)).collect();
        }
        let mut out: Vec<Go> = journal::named(&q).map(Go::Day).into_iter().collect();
        out.extend(self.journal.search(&q, 40).into_iter().map(|(d, i, _)| Go::Block(d, i)));
        out.extend(commands.into_iter().filter(|c| c.label(self).to_lowercase().contains(&q)).map(Go::Run));
        out
    }

    pub fn choose(&mut self, go: Go, tx: &mut Tx) {
        self.palette = None;
        match go {
            Go::Day(d) => self.go(Page::Day(d), tx),
            Go::Block(d, i) => {
                self.go(Page::Day(d), tx);
                if self.page == Page::Day(d)
                    && let Some(&id) = self.tree.order().get(i)
                {
                    self.focus(id, Some(usize::MAX), tx);
                    tx.scroll_center(block_key(id));
                }
            }
            Go::Run(c) => self.run(c, tx),
        }
    }

    pub fn run(&mut self, c: Command, tx: &mut Tx) {
        match c {
            Command::Today => return self.go(Page::Day(journal::today()), tx),
            Command::Fold => {
                // Whatever you were looking at stays where it is.
                let top = self.tops.borrow().iter().find(|p| p.1 > self.scroll.get() + 24.0).map(|p| p.0);
                if let Some(id) = self.me.or(top) {
                    tx.keep_on_screen(block_key(id));
                }
                self.fold = !self.fold;
                let _ = self.prefs.set("fold", &self.fold);
            }
            Command::Sidebar => {
                self.sidebar = !self.sidebar;
                let _ = self.prefs.set("sidebar", &self.sidebar);
            }
            Command::Dark => {
                let dark = !self.drawn_dark.get();
                self.dark = Some(dark);
                tx.color_motion(theme::MOVE);
                tx.set_color_scheme(if dark { rune::ColorScheme::Dark } else { rune::ColorScheme::Light });
                let _ = self.prefs.set("dark", &dark);
            }
            Command::Keys => {
                self.keys = !self.keys;
                return;
            }
            Command::Reveal => {
                self.save();
                let path = if self.path().exists() { self.path() } else { self.journal.folder.clone() };
                if tx.reveal_path(&path).is_err() {
                    self.say(format!("Your journal is in {}.", self.journal.folder.display()));
                }
            }
            Command::Folder => {
                let mut options = rune::FileDialogOptions::new();
                options.title = "Keep your journal in".into();
                options.directory = Some(self.journal.folder.clone()).filter(|f| f.is_dir());
                tx.open_folder(options, |s: &mut App, answer, tx| match answer {
                    Ok(Some(folder)) if s.save() => {
                        let _ = s.prefs.set("folder", &folder);
                        s.journal = Journal::open(folder);
                        s.listed += 1;
                        s.load(Page::Day(journal::today()));
                        s.arrive(tx);
                    }
                    Err(e) => s.say(format!("Couldn’t show the folder dialog: {e}.")),
                    _ => {}
                });
            }
        }
        if let Some(me) = self.me {
            tx.focus_when_shown(field_key(me), false);
        }
    }

    pub fn set_zoom(&mut self, zoom: f32) {
        self.zoom = (zoom.clamp(0.7, 2.0) * 10.0).round() / 10.0;
        let _ = self.prefs.set("zoom", &self.zoom);
    }
}

impl Command {
    pub fn label(self, s: &App) -> &'static str {
        match self {
            Command::Today => "Go to today",
            Command::Fold if s.fold => "Show every thought in full",
            Command::Fold => "Fold thoughts to one line",
            Command::Sidebar if s.sidebar => "Hide the list of days",
            Command::Sidebar => "Show the list of days",
            Command::Dark => "Switch between light and dark",
            Command::Folder => "Keep the journal in another folder…",
            Command::Reveal => "Show this day’s file",
            Command::Keys => "Keyboard shortcuts",
        }
    }
}

/// The same number from 0 to 1 for the same place, every time.
fn chance(x: i32, y: i32) -> f32 {
    let h = x.wrapping_mul(374_761_393).wrapping_add(y.wrapping_mul(668_265_263)) as u32 ^ 0x5bd1_e995;
    let h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    (h ^ (h >> 16)) as f32 / u32::MAX as f32
}

/// `text` part of the way out of noise, `t` from 0 to 1. Letters stand in for ones about as wide.
fn settling(text: &str, t: f32, step: i32) -> String {
    let last = text.chars().count().max(2) as f32 - 1.0;
    let one = |(i, c): (usize, char)| {
        let i = i as i32;
        if c.is_whitespace() || t >= 0.35 * i as f32 / last + 0.65 * chance(i, 7) {
            return c;
        }
        let set = match c {
            'i' | 'j' | 'l' | 'r' | 't' | 'f' => "ijlrtf",
            'm' | 'w' => "mw",
            'M' | 'W' => "MW",
            'I' | 'J' => "IJ",
            '0'..='9' => "0123456789",
            c if c.is_uppercase() => "ABCDEFGHKLNOPQRSTUVXYZ",
            c if c.is_lowercase() => "abcdeghknopqsuvxyz",
            _ => "·:;-_/|+",
        };
        set.chars().nth((chance(i, 100 + step) * set.chars().count() as f32) as usize).unwrap_or(c)
    };
    text.chars().enumerate().map(one).collect()
}

pub fn block_key(id: Id) -> String {
    format!("block-{id}")
}

pub fn field_key(id: Id) -> String {
    format!("field-{id}")
}

// ---- hooks ----

pub fn poll(s: &mut App, now: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    if let Some(start) = s.noise {
        let t = ((now - start) / NOISE) as f32;
        s.title.set(settling(&s.name(), t, ((now - start) / NOISE_STEP) as i32));
        if t < 1.0 {
            tx.wake_at(now + NOISE_STEP);
        } else {
            s.noise = None;
        }
    }
    if let Some(t) = &mut s.toast
        && !matches!(t.act, Some(Act::Conflict))
    {
        let until = *t.until.get_or_insert(now + TOAST);
        if until <= now {
            s.toast = None;
            changed = true;
            tx.animated();
        } else {
            tx.wake_at(until);
        }
    }
    if s.save_at.is_some_and(|t| t <= now) {
        let quiet = s.toast.is_none();
        s.save();
        changed = true;
        if quiet && s.toast.is_some() {
            tx.animated();
        }
    }
    changed
}

/// Coming back to the window. A page someone else changed is read again if there's nothing to lose.
pub fn window_focus(s: &mut App, on: bool, tx: &mut Tx) {
    if !on {
        s.save();
        return;
    }
    let now = std::fs::read_to_string(s.path()).ok();
    let old = s.disk.as_deref().is_some_and(crate::tree::is_strands);
    if !s.dirty && !old && now != s.disk && now.is_some() {
        s.load(s.page.clone());
        s.arrive(tx);
    }
}

pub fn close_request(s: &mut App, _: &mut Tx) -> CloseResponse {
    // A page that can't be saved says why, and keeps the window open.
    if s.save() { CloseResponse::Close } else { CloseResponse::Defer }
}

/// Shortcuts that work anywhere in the window.
pub fn shortcut(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let m = ev.mods;
    if s.palette.is_some() {
        return palette_key(s, ev, tx);
    }
    match &ev.key {
        Key::Command(c) if !m.alt => {
            match (c, m.shift) {
                ('z', false) => s.undo(false, tx),
                ('z', true) | ('y', false) => s.undo(true, tx),
                ('k' | 'f' | 'p', false) => s.open_palette(tx),
                ('s', false) => {
                    s.save();
                }
                ('t', false) => s.run(Command::Today, tx),
                ('.', false) => s.run(Command::Fold, tx),
                ('\\', false) => s.run(Command::Sidebar, tx),
                ('/' | '?', _) => s.run(Command::Keys, tx),
                ('[', false) => s.turn(false, tx),
                (']', false) => s.turn(true, tx),
                ('=' | '+', _) => s.set_zoom(s.zoom + 0.1),
                ('-' | '_', _) => s.set_zoom(s.zoom - 0.1),
                ('0', false) => s.set_zoom(1.0),
                ('b', false) => s.mark(Mark::Bold, tx),
                ('i', false) => s.mark(Mark::Italic, tx),
                ('u', false) => s.mark(Mark::Underline, tx),
                ('x', true) => s.mark(Mark::Strike, tx),
                _ => return false,
            }
            true
        }
        Key::Escape if s.keys => {
            s.keys = false;
            true
        }
        Key::Escape if s.toast.is_some() => {
            s.toast = None;
            true
        }
        Key::Escape => {
            s.let_go(tx);
            true
        }
        _ if m.cmd || m.alt || m.ctrl || m.logo || s.keys || tx.focused().is_some() => false,
        // With the caret nowhere, start writing and the words land at the end of the entry.
        Key::Enter => {
            s.carry_on(tx);
            true
        }
        Key::Text(t) if t != " " => {
            s.carry_on(tx);
            if let Some(me) = s.me {
                s.field(me).insert_user(t);
                s.typed(me, tx);
            }
            true
        }
        _ => false,
    }
}

fn palette_key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let offers = s.offers();
    let Some(p) = &mut s.palette else { return false };
    let last = offers.len().saturating_sub(1);
    match &ev.key {
        Key::Escape => s.close_palette(tx),
        Key::Down => {
            p.at = if p.at >= last { 0 } else { p.at + 1 };
            tx.scroll_into_view(format!("offer-{}", p.at));
        }
        Key::Up => {
            p.at = if p.at == 0 { last } else { p.at - 1 };
            tx.scroll_into_view(format!("offer-{}", p.at));
        }
        Key::Enter => {
            if let Some(go) = offers.get(p.at.min(last)).cloned() {
                s.choose(go, tx);
            }
        }
        Key::Tab => {}
        Key::Command('k' | 'f' | 'p') => s.close_palette(tx),
        _ => return false,
    }
    true
}
