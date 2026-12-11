//! The app's state and everything that changes it.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use rune::{Block, ClipboardContent, CloseResponse, ImageCache, Key, KeyEvent, Mark, Mods, TextEdit, Tx, prefs::Prefs};
use zeroize::Zeroize;

pub use crate::journal::Page;
use crate::export::{self, Format};
use crate::history::{self, Pace};
use crate::journal::{self, Backlink, CAME_FROM, Day, Journal, Note};
use crate::search::{self, Query};
use crate::sync::{self, SyncState};
use crate::tree::{Id, ROOT, Tree, blank, slice};
use crate::update::{self, News};
use crate::{format, layout, map, picture, seal, task, theme, typing};

const AUTOSAVE: f64 = 0.6;
const TOAST: f64 = 6.0;
/// Typing without a pause this long undoes as one step.
const PAUSE: f64 = 0.8;
const STEPS: usize = 500;
/// Long enough for the page to have finished sliding along.
const SLID: f64 = 0.8;
/// How many searches are remembered, and for how many seconds.
const PICKS: usize = 100;
const PICKED: i64 = 21 * 24 * 60 * 60;
/// How long the name of the day takes to settle, and how often it changes on the way.
const NOISE: f64 = 0.6;
const NOISE_STEP: f64 = 0.055;
/// How often the files are looked at for changes made outside Whorl.
const CHECK: f64 = 2.0;
/// How often to sync while the app is open, and how soon after a save.
const SYNC_EVERY: f64 = 30.0;
const SYNC_AFTER_SAVE: f64 = 3.0;

/// Text with its `[[links]]` marked, as typing would leave it.
fn wiki_text(text: &str) -> TextEdit {
    let mut edit = TextEdit::new(text).rich();
    format::link_wikis(&mut edit);
    edit
}

/// How long an encrypted vault can go without a key or a pointer before it locks itself.
const IDLE: f64 = 10.0 * 60.0;

/// The dialogs for making a vault encrypted, or making it plain again.
pub enum VaultDialog {
    /// Choosing a passphrase, typed twice. `say` is what's wrong with it, if anything.
    Encrypt { pass: Box<TextEdit>, again: Box<TextEdit>, say: Option<String> },
    /// Taking the encryption off.
    Decrypt,
}

/// The writing as it stood, and where the caret was.
#[derive(Clone)]
struct Snap {
    /// A note's title.
    head: String,
    tree: Tree,
    me: Option<Id>,
}

#[derive(Default)]
struct History {
    undo: Vec<Snap>,
    redo: Vec<Snap>,
    /// The block being typed in, or `ROOT` for the title, and when its last letter landed.
    run: Option<(Id, f64)>,
}

#[derive(Clone)]
pub enum Act {
    Undo,
    /// A note was deleted: where it went, where it was, and whether it was open.
    Restore { from: PathBuf, to: PathBuf, open: bool },
    /// A new version is in place, or it's out but has to be fetched by hand.
    Restart,
    Download,
    /// The file changed on disk: keep what's here, or take what's there.
    Conflict,
    /// A file was exported: show it.
    Show(PathBuf),
}

/// Where syncing with the server stands, for the settings to say.
#[derive(Clone, Debug, PartialEq)]
pub enum SyncStatus {
    /// No server or token yet.
    NotSet,
    Syncing,
    /// Finished at this time, or not yet when there's no time.
    Synced(Option<i64>),
    /// The server couldn't be reached: carry on and try again next time.
    Offline,
    Failed(String),
}

/// What a failed sync says in the settings: one plain sentence, whatever the
/// detailed error underneath it was (those stay for logs and tests).
fn sync_message(err: &str) -> String {
    let has = |needle: &str| err.contains(needle);
    if has("token") {
        "The server doesn’t recognise this token — check it and sync again.".into()
    } else if has("different from its hash") || has("different bytes") {
        "Something arrived damaged from the server. Sync again.".into()
    } else if has("on the server's list") || has("on the server’s list") {
        "The server listed a page but didn’t send it. Sync again.".into()
    } else if has("couldn't write") || has("couldn’t write") {
        "Whorl couldn’t save a page that came from the server.".into()
    } else if has("couldn't delete") || has("couldn’t delete") {
        "Whorl couldn’t delete a page that’s gone from the server.".into()
    } else if has("conflict copy") {
        "Whorl couldn’t keep a copy of a page that changed in two places.".into()
    } else if has("didn't read") || has("didn’t read") {
        "The server sent something Whorl couldn’t read. Sync again.".into()
    } else if has("doesn't have that vault") || has("doesn’t have that vault") {
        "The server couldn’t find that — check the server and vault name, then sync again.".into()
    } else if has("answered") {
        "The server couldn’t finish that. Try again in a moment.".into()
    } else if sync::Outcome::offline(err) {
        "Offline".into()
    } else {
        "Sync didn’t finish. Try again in a moment.".into()
    }
}

/// What a failed server update says in the settings: the server's own plain
/// sentences as they are, the familiar ones mapped for token and offline.
fn server_message(err: &str) -> String {
    if err.contains("token") {
        "The server doesn’t recognise this token — check it and sync again.".into()
    } else if sync::Outcome::offline(err) {
        "Couldn’t reach the server.".into()
    } else {
        err.to_owned()
    }
}

/// What's known about the server itself, for the settings to say.
#[derive(Clone, Debug, PartialEq)]
pub enum ServerUpdate {
    /// Not looked at this time the settings have been open.
    Unknown,
    Checking,
    /// The server's version, from asking it; whether it's newest isn't known.
    Known(String),
    /// Asked to update, and the server already was the newest.
    Current(String),
    /// An update is under way on the server, to this version.
    Updating(String),
    /// The server is now this version, having been updated from here.
    Updated(String),
    Failed(String),
    /// The server predates updating itself (no `/api/update` endpoints).
    TooOld,
}

/// What's known about a newer version, for the settings to say.
#[derive(Clone, Debug, PartialEq)]
pub enum Updates {
    Unknown,
    Checking,
    Current,
    Failed,
    /// In place for the next launch.
    Ready(String),
    /// Out, but to be fetched by hand.
    Out(String),
}

pub struct Toast {
    pub text: String,
    pub act: Option<Act>,
    until: Option<f64>,
}

pub struct Palette {
    pub query: TextEdit,
    pub at: usize,
    pub offers: Vec<Offer>,
}

/// The picker that `[[` opens: the pages whose names match the words typed after the brackets, in a
/// small list beside the writing, so a link can be made without leaving the line.
pub struct LinkPick {
    pub id: Id,
    /// Where the `[[` starts in the block.
    pub at: usize,
    pub offers: Vec<Offer>,
    pub picked: usize,
}

/// One line of the palette.
pub struct Offer {
    pub go: Go,
    pub label: String,
    /// The parts of the label that were searched for.
    pub marks: Vec<std::ops::Range<usize>>,
}

/// The earlier versions of the open page, while they're being looked back over.
pub struct Versions {
    /// The newest first.
    pub list: Vec<history::Version>,
    pub at: usize,
    /// How the one picked differs from the page as it is now.
    pub lines: Vec<history::Change>,
}

/// What a menu is for: a page or folder in the sidebar, the vaults, or the writing on the page.
#[derive(Clone, Debug, PartialEq)]
pub enum On {
    Page(Page),
    Folder(PathBuf),
    Vaults,
    Writing,
    /// How the notes are ordered.
    Sort,
}

pub struct Menu {
    pub on: On,
    pub x: f32,
    pub y: f32,
    pub items: Vec<Item>,
    pub at: Option<usize>,
    /// What had the focus before.
    back: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    NewNote,
    Rename,
    Copy,
    History,
    /// Shows the folders it could go in.
    Move,
    To(PathBuf),
    NewFolder,
    Reveal,
    Delete,
    Vault(PathBuf),
    OpenVault,
    /// Takes the open vault off the list. Its files stay where they are.
    Forget,
    /// Pins the page to the top of the sidebar, or unpins it.
    Pin,
    Print,
    ExportPdf,
    ExportHtml,
    /// Notes ordered by name, or with the last one written in first.
    ByName(bool),
}

impl Item {
    pub fn label(&self, s: &App) -> String {
        match self {
            Item::NewNote => "New note".into(),
            Item::Rename => "Rename".into(),
            Item::Copy => "Copy as Markdown".into(),
            Item::History => "History".into(),
            Item::Move => "Move to folder…".into(),
            Item::To(folder) if *folder == s.journal.notes_folder() => "No folder".into(),
            Item::To(folder) => s.journal.folder_name(folder),
            Item::NewFolder => "New folder…".into(),
            Item::Reveal if s.menu.as_ref().is_some_and(|m| matches!(m.on, On::Page(_) | On::Writing)) => "Show file".into(),
            Item::Reveal => "Show in files".into(),
            Item::Delete => "Delete".into(),
            Item::Vault(folder) => vault_name(folder),
            Item::OpenVault => "Open vault…".into(),
            Item::Forget => "Remove from list".into(),
            Item::Pin if s.menu_page().is_some_and(|p| s.is_pinned(&p)) => "Unpin".into(),
            Item::Pin => "Pin".into(),
            Item::Print => "Print…".into(),
            Item::ExportPdf => "Export PDF…".into(),
            Item::ExportHtml => "Export HTML…".into(),
            Item::ByName(true) => "Name".into(),
            Item::ByName(false) => "Last edited".into(),
        }
    }

    /// Comes after a line, away from what's above it.
    pub fn is_apart(&self) -> bool {
        matches!(self, Item::Delete | Item::OpenVault | Item::NewFolder | Item::Print)
    }
}

/// Whether a page can be pinned. A file from elsewhere has no place in the sidebar to be pinned to.
fn pinnable(page: &Page) -> bool {
    matches!(page, Page::Day(_) | Page::Note(_))
}

/// The page a menu is about: the one it was opened on, or the page open for the writing.
fn on_page(on: &On, open: &Page) -> Option<Page> {
    match on {
        On::Page(page) => Some(page.clone()),
        On::Writing => Some(open.clone()),
        On::Folder(_) | On::Vaults | On::Sort => None,
    }
}

pub fn vault_name(folder: &Path) -> String {
    folder.file_name().unwrap_or(folder.as_os_str()).to_string_lossy().into_owned()
}

/// The find bar over the page. Matches are looked for in every block, the entry and thoughts.
pub struct Find {
    pub query: TextEdit,
    pub with: TextEdit,
    /// Whether the row for replacing is showing.
    pub replacing: bool,
    /// Every match in reading order: the block it's in, and where.
    pub hits: Vec<(Id, std::ops::Range<usize>)>,
    /// The match that's current, when there's one.
    pub at: Option<usize>,
}

/// A folder being named in the sidebar.
pub struct Naming {
    /// The folder, or nothing for a new one.
    pub folder: Option<PathBuf>,
    /// A note to put in it once there is one.
    note: Option<Page>,
    pub name: TextEdit,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    Today,
    /// Nothing open: the centred actions and recent notes, in place of the page.
    Home,
    New,
    Delete,
    Fold,
    /// Only the entry, without the thoughts that came from it.
    Alone,
    /// A map of this page, or of the whole vault.
    Map,
    VaultMap,
    Sidebar,
    Dark,
    Bigger,
    Smaller,
    Folder,
    NewFolder,
    Reveal,
    Find,
    Keys,
    /// Words, days and streaks, with a year's days on a grid.
    Stats,
    /// Looking for new versions by itself, on or off.
    Updates,
    /// Looking for a new version now.
    Check,
    Restart,
    Settings,
    /// Checking spelling in the writing, on or off.
    Spelling,
    /// Pins the page open, to the top of the sidebar, or unpins it.
    Pin,
    ExportPdf,
    ExportHtml,
    Print,
    /// The earlier versions of this page.
    History,
    /// The thought the caret is in, with what it led to, becomes a note of its own.
    MakeNote,
    /// Locks an encrypted vault until its passphrase is given.
    Lock,
    Encrypt,
    Decrypt,
    /// A table where the caret is.
    Table,
    /// A footnote where the caret is, with its note at the foot of the entry.
    Footnote,
    /// Syncing with the server now.
    SyncNow,
    /// Updating the server itself to the newest release.
    UpdateServer,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Go {
    Open(Page),
    /// A `[[link]]` to a name, from a picker opened by typing `[[`.
    Link(String),
    /// A block of a page, and where in it to put the caret.
    Block(Page, usize, usize),
    Run(Command),
}

/// The backlinks of a page, keyed by the journal's version and the page.
type Backs = Option<((u64, Page), Rc<Vec<Backlink>>)>;

pub struct App {
    /// Display maths is typeset in the background; this is how the page hears that it's done.
    pub math: rune_kit::math::Client,
    pub journal: Journal,
    pub page: Page,
    /// Nothing is open: the centred actions and recent notes stand in place of the page, which is
    /// still loaded underneath.
    pub home: bool,
    /// A note's title, which is also the name of its file.
    pub head: TextEdit,
    retitled: bool,
    pub tree: Tree,
    /// The block with the caret in it. Its chain is lit and open.
    pub me: Option<Id>,
    /// Long thoughts are cut short until they're opened. Off, everything is in full.
    pub fold: bool,
    pub sidebar: bool,
    pub side_w: f32,
    /// How many rows of notes show, once that's been chosen.
    pub split: Option<usize>,
    /// `None` follows the system.
    pub dark: Option<bool>,
    /// Whether the writing is checked for spelling.
    pub spelling: bool,
    /// Notes in the sidebar go by name, not the last one written in first.
    pub by_name: bool,
    pub zoom: f32,
    pinch: f32,
    pub palette: Option<Palette>,
    /// The `[[` picker, while it's open.
    pub link: Option<LinkPick>,
    pub find: Option<Find>,
    /// The earlier versions of the page, while they're open.
    pub versions: Option<Versions>,
    pub menu: Option<Menu>,
    /// Where the new version is, once there's one in place.
    update: Option<PathBuf>,
    pub updates: Updates,
    /// The sync settings, as typed: the server and vault name go into this vault's
    /// `.whorl-sync`, the token into prefs.
    pub sync_server: TextEdit,
    pub sync_token: TextEdit,
    pub sync_vault: TextEdit,
    pub sync_status: SyncStatus,
    /// This vault's sync state as saved and last synced. The fields above are what's
    /// typed, which only takes over when a sync is asked for.
    sync_state: SyncState,
    /// The token as prefs has it, so a change in the field is only written once.
    sync_saved_token: String,
    pub server_update: ServerUpdate,
    /// Which server look/update is running, so a stale answer lands nowhere.
    server_gen: u64,
    /// A sync is running on its thread.
    syncing: bool,
    /// When to sync next in the background, and which attempt is running.
    sync_at: Option<f64>,
    sync_gen: u64,
    pub naming: Option<Naming>,
    /// The folder a note is being dragged over.
    pub over: Option<PathBuf>,
    /// Folders that are closed in the sidebar.
    closed: Vec<PathBuf>,
    /// Thoughts are hidden, and only the entry shows.
    pub alone: bool,
    pub keys: bool,
    pub settings: bool,
    /// A picture of the page or the vault, in place of the page, when it's open.
    pub map: Option<map::Map>,
    /// The dialog for encrypting the vault or taking it off, while it's open.
    pub vault: Option<VaultDialog>,
    /// The passphrase on the lock screen, and why the vault locked if it wasn't asked to.
    pub unlock: TextEdit,
    pub unlock_wrong: bool,
    pub locked_why: Option<&'static str>,
    /// When a key or the pointer last moved, for locking an encrypted vault that's been left.
    pub touched: f64,
    /// The statistics panel, open at this year, when it is.
    pub stats: Option<i16>,
    pub toast: Option<Toast>,
    pub dirty: bool,
    last: Snap,
    history: History,
    /// What the file held when it was last read or written here. `None` when there wasn't one.
    disk: Option<String>,
    save_at: Option<f64>,
    /// When to take back the room that's kept while the page slides out of a column that went.
    slid_at: Option<f64>,
    /// When to look at the files again for changes made outside Whorl.
    check_at: Option<f64>,
    /// The page's scroll offset, and whether it was drawn dark, kept by the view.
    pub scroll: Rc<Cell<f32>>,
    pub drawn_dark: Rc<Cell<bool>>,
    /// How wide the page is, and how far along it's scrolled.
    pub seen: Rc<Cell<(f32, f32)>>,
    /// Where the caret is across the window, kept by the view.
    pub caret: Rc<Cell<Option<f32>>>,
    /// Counts the pages opened, so each is drawn as its own.
    pub turned: u64,
    /// What links to the open page, kept until a save changes the journal.
    backs: RefCell<Backs>,
    /// Where each paragraph ends on the page.
    pub tops: Rc<RefCell<Vec<(Id, f32)>>>,
    pub thumb: rune::Live<[f32; 2]>,
    pub across: rune::Live<[f32; 2]>,
    /// Moves the dots behind everything along with the page.
    pub lift: rune::Live<[f32; 2]>,
    /// How far down each of `LISTS` is, kept by the view, and when to line them up.
    pub lists: [Rc<Cell<f32>>; 2],
    line_up: Option<f64>,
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
    /// Decodes pictures on other threads, and wakes the window when one's ready. Its waker is set
    /// at startup.
    pub pictures: ImageCache,
    /// How many pixels wide and tall each picture is, once its header has been read.
    sizes: RefCell<HashMap<PathBuf, [u32; 2]>>,
    /// How tall each block's field measured on screen (`field width bits, text length, height`),
    /// kept so a block that isn't drawn right now still takes the room it measured last time.
    /// Cleared when a different writing is loaded or undone to.
    pub heights: RefCell<crate::layout::IdMap<(u32, usize, f32)>>,
    /// The blocks drawn by the last view build. A block not drawn then has no measured size to
    /// ask the layout for this time, so asking would only come back empty.
    pub drawn: RefCell<crate::layout::IdMap<()>>,
    /// Where the page was scrolled to at the last view build. Scrolling on its own doesn't
    /// rebuild the view, so `poll` watches for it carrying the viewport past what was built.
    pub built_at: Cell<(f32, f32)>,
}

impl App {
    pub fn new(prefs: Prefs, folder: PathBuf) -> App {
        let tree = Tree::default();
        let sync_state = SyncState::load(&folder);
        let sync_saved_token: String = prefs.get("sync_token").unwrap_or_default();
        let sync_status = if sync_state.configured() && !sync_saved_token.trim().is_empty() {
            SyncStatus::Synced(sync_state.last)
        } else {
            SyncStatus::NotSet
        };
        App {
            math: rune_kit::math::Client::default(),
            journal: Journal::open(folder),
            page: Page::Day(journal::today()),
            home: false,
            last: Snap { head: String::new(), tree: tree.clone(), me: None },
            head: TextEdit::default(),
            retitled: false,
            tree,
            me: None,
            fold: prefs.get("fold").unwrap_or(true),
            sidebar: prefs.get("sidebar").unwrap_or(true),
            side_w: prefs.get("side_width").unwrap_or(crate::view::SIDE_W),
            split: prefs.get("split"),
            dark: prefs.get("dark"),
            // A browser has no spell checker to ask, here.
            spelling: prefs.get("spellcheck").unwrap_or(true) && !cfg!(target_arch = "wasm32"),
            by_name: prefs.get("sort_by_name").unwrap_or(false),
            zoom: prefs.get("zoom").unwrap_or(1.0),
            pinch: 0.0,
            palette: None,
            link: None,
            find: None,
            versions: None,
            menu: None,
            update: None,
            updates: Updates::Unknown,
            sync_server: TextEdit::new(sync_state.server.clone()),
            sync_token: TextEdit::new(sync_saved_token.clone()),
            sync_vault: TextEdit::new(sync_state.vault.clone()),
            sync_status,
            sync_state,
            sync_saved_token,
            server_update: ServerUpdate::Unknown,
            server_gen: 0,
            syncing: false,
            sync_at: None,
            sync_gen: 0,
            naming: None,
            over: None,
            closed: prefs.get("closed").unwrap_or_default(),
            alone: false,
            keys: false,
            settings: false,
            map: None,
            vault: None,
            unlock: TextEdit::default(),
            unlock_wrong: false,
            locked_why: None,
            touched: 0.0,
            stats: None,
            toast: None,
            dirty: false,
            history: History::default(),
            disk: None,
            save_at: None,
            slid_at: None,
            check_at: None,
            scroll: Rc::default(),
            drawn_dark: Rc::default(),
            seen: Rc::new(Cell::new((1000.0, 0.0))),
            caret: Rc::default(),
            turned: 0,
            backs: RefCell::default(),
            tops: Rc::default(),
            thumb: rune::Live::new([0.0, 0.0]),
            across: rune::Live::new([0.0, 0.0]),
            lift: rune::Live::new([0.0, 0.0]),
            lists: Default::default(),
            line_up: None,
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
            pictures: ImageCache::new(Arc::new(|| {})),
            sizes: RefCell::default(),
            heights: RefCell::default(),
            drawn: RefCell::default(),
            built_at: Cell::new((0.0, 0.0)),
        }
    }

    /// Opens on home, with nothing open, or on the file named on the command line.
    pub fn launch(prefs: Prefs, file: Option<PathBuf>) -> App {
        // In a browser the vault is the server's: one in-memory folder, filled by sync.
        #[cfg(target_arch = "wasm32")]
        let folder = PathBuf::from("vault");
        #[cfg(not(target_arch = "wasm32"))]
        let folder = std::env::var_os("WHORL_DIR").map(PathBuf::from).or_else(|| prefs.get("folder")).unwrap_or_else(journal::default_folder);
        #[cfg(target_arch = "wasm32")]
        crate::web::restore_state(&folder);
        update::ON.store(prefs.get("updates").unwrap_or(true), Ordering::Relaxed);
        let mut app = App::new(prefs, folder);
        // The web app syncs with the server it was served from, and until a token is written
        // in the settings (kept in localStorage with the other prefs) it asks for one there.
        #[cfg(target_arch = "wasm32")]
        {
            if app.sync_state.server.trim().is_empty() {
                let origin = crate::web::origin();
                app.sync_state.server = origin.clone();
                app.sync_server = TextEdit::new(origin);
            }
            if app.sync_saved_token.trim().is_empty() {
                app.settings = true;
            }
        }
        let opens_file = file.is_some();
        let page = match file {
            Some(f) => app.page_of(&f),
            None => Page::Day(journal::today()),
        };
        app.load(page);
        app.home = !opens_file;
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
        if !self.fold || self.tree.is_paragraph(id) || self.tree[id].is_blank() || self.tree.picture(id).is_some() {
            return true;
        }
        // `id` is on the chain from the caret's block up to its paragraph, or it is the caret's
        // block's parent (which that chain already includes).
        self.me.is_some_and(|me| {
            let mut at = me;
            loop {
                if at == id || at == ROOT {
                    return at == id;
                }
                at = self.tree[at].parent;
            }
        })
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

    /// What the page shows of the writing.
    pub fn shown(&self) -> Cow<'_, Tree> {
        if self.alone { Cow::Owned(self.tree.trunk()) } else { Cow::Borrowed(&self.tree) }
    }

    /// Whether what `id` led to shows beside it.
    fn is_boxed(&self, id: Id) -> bool {
        !self.alone && !self.tree[id].kids.is_empty()
    }

    /// Slides along so that `id` can be seen, with what it led to. It moves as everything else
    /// does, so a thought that starts a new column comes in with the page.
    fn slide(&mut self, id: Id, tx: &mut Tx) {
        let (w, x) = self.seen.get();
        let to = layout::along(w, self.shown().columns(), x, self.tree.depth(id), self.is_boxed(id));
        // Even when it's in view already, so a slide to somewhere else stops.
        tx.scroll_to_with("across", to.unwrap_or(x), 0.0, theme::MOVE);
        if x > 0.0 {
            let at = tx.clock() + SLID;
            self.slid_at = Some(at);
            tx.wake_at(at);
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
        // The `[[` picker closes once the caret is out of the brackets.
        self.link_look();
    }

    /// The field for `id` has just taken the caret, by a press or Tab.
    pub fn entered(&mut self, id: Id, tx: &mut Tx) {
        if self.me != Some(id) && self.tree.has(id) {
            // What was pressed stays under the pointer while the rest makes room.
            tx.keep_on_screen(block_key(id));
            self.settle_on(Some(id));
            self.slide(id, tx);
        }
    }

    /// Puts the caret in `id`, at `at` or wherever it last was.
    pub fn focus(&mut self, id: Id, at: Option<usize>, tx: &mut Tx) {
        if !self.tree.has(id) || id == ROOT {
            return;
        }
        // There's no going to a thought that's hidden.
        self.alone &= self.tree.is_paragraph(id);
        self.settle_on(Some(id));
        if let Some(at) = at {
            self.field(id).set_caret(at);
        }
        self.caret_moved();
        tx.focus_when_shown(field_key(id), false);
        tx.scroll_into_view(here_key(id));
        self.slide(id, tx);
    }

    /// Opens a folded thought where it is.
    pub fn press(&mut self, id: Id, tx: &mut Tx) {
        tx.keep_on_screen(block_key(id));
        self.settle_on(Some(id));
        self.field(id).set_caret(usize::MAX);
        self.caret_moved();
        tx.focus_when_shown(field_key(id), false);
        self.slide(id, tx);
    }

    /// Moves on to the block above or below, keeping the caret's place across the page.
    fn step_to(&mut self, id: Id, up: bool, tx: &mut Tx) {
        let x = self.caret.get();
        self.focus(id, Some(if up { usize::MAX } else { 0 }), tx);
        if let Some(x) = x {
            // Far past the field, so it finds the last line, or the first.
            tx.text_offset_at(field_key(id), x, if up { 1e6 } else { -1e6 }, move |s: &mut App, at, _| {
                if let Some(at) = at.filter(|_| s.me == Some(id)) {
                    s.field(id).set_caret(at);
                    s.caret_moved();
                }
            });
        }
    }

    /// The page may still be sliding along.
    pub fn is_sliding(&self) -> bool {
        self.slid_at.is_some()
    }

    pub fn focus_title(&mut self, tx: &mut Tx) {
        self.settle_on(None);
        tx.focus_when_shown(TITLE, false);
        tx.scroll_into_view(TITLE);
    }

    /// The title has just taken the caret.
    pub fn entered_title(&mut self) {
        self.settle_on(None);
    }

    /// A key in a note's title. It's one line, and the writing comes after it.
    pub fn title_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let m = ev.mods;
        let on = match ev.key {
            Key::Enter => true,
            Key::Tab if m.shift => return true,
            Key::Tab => true,
            Key::Down => !m.shift && tx.input_at_visual_edge(TITLE, false) == Some(true),
            _ => false,
        };
        if on && !self.head.is_composing() {
            let first = self.tree.paragraphs()[0];
            self.focus(first, Some(0), tx);
            return true;
        }
        false
    }

    pub fn title_typed(&mut self, tx: &mut Tx) {
        if self.head.text.contains('\n') {
            let (line, at) = (self.head.text.replace('\n', " "), self.head.focus);
            self.head = TextEdit::new(line);
            self.head.focused = true;
            self.head.set_caret(at);
        }
        self.retitled = true;
        self.letters(ROOT, tx);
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

    fn snap(&self) -> Snap {
        Snap { head: self.head.text.clone(), tree: self.tree.clone(), me: self.me }
    }

    fn record(&mut self, tx: &mut Tx) {
        self.whole = false;
        let now = self.snap();
        self.history.undo.push(std::mem::replace(&mut self.last, now));
        if self.history.undo.len() > STEPS {
            self.history.undo.remove(0);
        }
        self.history.redo.clear();
        self.touched(tx);
    }

    /// Letters went into `id`. A run of them undoes together.
    pub fn typed(&mut self, id: Id, tx: &mut Tx) {
        if let Some(body) = self.tree.body(id) {
            format::link_wikis(body);
        }
        let opened = self.opened_link(id).filter(|_| self.palette.is_none() && self.tree.has(id));
        if let Some(last) = self.tree.has(id).then(|| self.tree.settle(id)).flatten() {
            self.step(tx);
            return self.focus(last, None, tx);
        }
        self.letters(id, tx);
        match opened {
            Some(at) => self.open_link(id, at),
            None => self.link_look(),
        }
    }

    fn letters(&mut self, id: Id, tx: &mut Tx) {
        self.hands = false;
        let now = tx.clock();
        if self.history.run.is_some_and(|(run, t)| run == id && now - t < PAUSE) {
            self.last = self.snap();
            self.touched(tx);
        } else {
            self.record(tx);
        }
        self.history.run = Some((id, now));
    }

    fn touched(&mut self, tx: &mut Tx) {
        self.find_look();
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
        self.heights.borrow_mut().clear();
        self.drawn.borrow_mut().clear();
        self.me = snap.me.filter(|&id| self.tree.has(id));
        for id in self.tree.order() {
            self.field(id).focused = false;
        }
        self.touched(tx);
        if self.head.text != snap.head {
            self.head = TextEdit::new(snap.head);
            self.head.set_caret(usize::MAX);
            self.retitled = true;
            return self.focus_title(tx);
        }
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

    /// A new block after `id`: the next paragraph, or another thought below it. From one that's
    /// still empty there's nothing more to add, so it steps back out.
    pub fn beside(&mut self, id: Id, tx: &mut Tx) {
        if self.tree[id].is_blank() && self.tree[id].kids.is_empty() {
            let did = self.tree.outdent(id);
            self.moved(id, did, tx);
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

    /// The block the caret is in, or else the last paragraph of the entry.
    fn here(&self) -> Id {
        self.me.filter(|&me| self.tree.has(me)).unwrap_or_else(|| *self.tree.paragraphs().last().expect("a paragraph"))
    }

    /// A footnote where the caret is, numbered after any on the page, and its note at the foot of
    /// the entry, which the caret goes to.
    fn insert_footnote(&mut self, tx: &mut Tx) {
        let mut n = 1;
        while self.tree.order().iter().any(|&id| self.tree[id].body.text.contains(&format!("[^{n}]"))) {
            n += 1;
        }
        let id = self.here();
        self.field(id).insert(&format!("[^{n}]"));
        let last = *self.tree.paragraphs().last().expect("a paragraph");
        let note = self.tree.add(ROOT, self.tree.place(last) + 1, blank());
        self.field(note).insert(&format!("[^{n}]: "));
        self.step(tx);
        self.focus(note, Some(usize::MAX), tx);
    }

    /// Enter: a new line. A thought, and a paragraph with a box round it, keep it inside. Plain
    /// writing has no box to keep it in, so there each paragraph is its own, ready to branch.
    fn enter(&mut self, id: Id, tx: &mut Tx) -> bool {
        if typing::in_table(&self.tree[id].body) {
            typing::table_enter(self.field(id));
            self.step(tx);
            self.focus(id, None, tx);
            return true;
        }
        let body = &self.tree[id].body;
        let line = body.line_range(body.line_of_byte(body.focus));
        match body.active_block() {
            Block::Code => return false,
            b if b.is_list() && body.anchor == body.focus && task::is_box_only(&body.text[line.clone()]) => {
                // An empty item goes with its box.
                let body = self.field(id);
                body.set_selection(line.start, line.end);
                body.insert("");
                let line = body.line_range(body.line_of_byte(body.focus));
                self.leave_list(id, line, tx);
                return true;
            }
            b if b.is_list() && (!body.text[line.clone()].trim().is_empty() || body.anchor != body.focus) => return false,
            b if b.is_list() => {
                self.leave_list(id, line, tx);
                return true;
            }
            Block::Quote if !self.tree.is_paragraph(id) => return false,
            Block::Paragraph if !self.tree.is_paragraph(id) || self.is_boxed(id) => {
                let line = KeyEvent { key: Key::Enter, mods: Mods { shift: true, ..Mods::default() } };
                let body = self.field(id);
                body.set_return_inserts_newline(true);
                body.key(&line, None);
                self.step(tx);
                self.focus(id, None, tx);
                return true;
            }
            _ => {}
        }
        if self.tree[id].is_blank() && self.tree[id].kids.is_empty() {
            return true;
        }
        let new = if body.range() == (0, 0) && !body.text.is_empty() {
            let (parent, at) = (self.tree[id].parent, self.tree.place(id));
            self.tree.add(parent, at, blank())
        } else {
            let new = self.tree.split(id);
            // A heading or a quote ends with its line.
            if self.tree[new].is_blank() {
                self.field(new).set_block(Block::Paragraph);
            }
            new
        };
        self.me = Some(new);
        self.step(tx);
        self.focus(new, Some(0), tx);
        true
    }

    /// Enter on an empty item, at `line`: out a level, and then out of the list.
    fn leave_list(&mut self, id: Id, line: std::ops::Range<usize>, tx: &mut Tx) {
        let len = self.tree[id].body.text.len();
        let nested = self.tree[id].body.active_block().list_level().is_some_and(|l| l > 0);
        if nested {
            self.field(id).outdent_list();
        } else if len == 0 || !self.tree.is_paragraph(id) {
            // The thought carries on under its list.
            self.field(id).set_block(Block::Paragraph);
        } else {
            // The items after it carry on as a list of their own.
            let more = line.end < len;
            self.field(id).set_selection(line.start.saturating_sub(1), if more { line.end + 1 } else { len });
            let rest = self.tree.split(id);
            let to = if line.start == 0 {
                id
            } else if more {
                let (parent, at) = (self.tree[rest].parent, self.tree.place(rest));
                self.tree.add(parent, at, blank())
            } else {
                rest
            };
            self.field(to).set_block(Block::Paragraph);
            self.me = Some(to);
            self.step(tx);
            return self.focus(to, Some(0), tx);
        }
        self.step(tx);
    }

    /// Tab at the start of a list item moves it in or out, one level below the item before it at
    /// most. Anywhere else Tab branches.
    fn nest(&mut self, id: Id, out: bool, tx: &mut Tx) -> bool {
        let body = &self.tree[id].body;
        let n = body.line_of_byte(body.focus);
        let Some(level) = body.active_block().list_level() else { return false };
        if body.anchor != body.focus || body.focus != body.line_range(n).start {
            return false;
        }
        let above = n.checked_sub(1).and_then(|n| body.blocks()[n].list_level());
        let can = if out { level > 0 } else { above.is_some_and(|a| level <= a) };
        if can {
            if out { self.field(id).outdent_list() } else { self.field(id).indent_list() };
            self.step(tx);
        }
        // Where there's nothing to move under, it's an ordinary Tab, unless the item is empty.
        can || (!out && self.tree[id].is_blank())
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
        if self.link_key(id, ev, tx) {
            return true;
        }
        if self.tree.picture(id).is_some() && self.picture_key(id, ev, tx) {
            return true;
        }
        let m = ev.mods;
        let plain = !m.shift && !m.cmd && !m.ctrl && !m.alt && !m.logo;
        let is_blank = self.tree[id].is_blank() && self.tree[id].kids.is_empty();
        let (a, b) = self.tree[id].body.range();
        let len = self.tree[id].body.text.len();
        let field = field_key(id);
        match &ev.key {
            Key::Enter if plain => return self.format_key(id, ev, tx) || self.enter(id, tx),
            Key::Enter if m.cmd && !m.alt && !m.shift => {
                self.beside(id, tx);
                return true;
            }
            Key::Tab if (plain || m.shift) && typing::in_table(&self.tree[id].body) => {
                typing::table_tab(self.field(id), m.shift);
                return true;
            }
            Key::Tab if (plain || m.shift) && self.nest(id, m.shift, tx) => return true,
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
                self.hop(&ev.key, tx);
                return true;
            }
            Key::Up | Key::Down | Key::Left | Key::Right if m.alt && !m.cmd => {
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
                match self.above(id) {
                    Some(to) => self.step_to(to, true, tx),
                    None if self.tree.is_paragraph(id) && matches!(self.page, Page::Note(_)) => self.focus_title(tx),
                    None => {}
                }
                return true;
            }
            Key::Down if plain && tx.input_at_visual_edge(&field, false) == Some(true) => {
                if let Some(to) = self.below(id) {
                    self.step_to(to, false, tx);
                }
                return true;
            }
            Key::Left if plain && (a, b) == (0, 0) => {
                let parent = self.tree[id].parent;
                // The entry reads as one piece of writing, so the caret runs on through it.
                let to = if parent == ROOT { self.tree.before(id) } else { Some(parent) };
                if let Some(to) = to {
                    self.focus(to, Some(usize::MAX), tx);
                }
                return true;
            }
            Key::Right if plain && (a, b) == (len, len) => {
                let on = if self.tree.is_paragraph(id) { self.tree.after(id) } else { None };
                if let Some(to) = self.tree[id].kids.first().copied().filter(|_| !self.alone).or(on) {
                    self.focus(to, Some(0), tx);
                }
                return true;
            }
            _ => {}
        }
        self.format_key(id, ev, tx)
    }

    /// From block to block, the way the page looks, wherever the caret is in this one.
    fn hop(&mut self, key: &Key, tx: &mut Tx) {
        let Some(id) = self.me.filter(|&id| self.tree.has(id)) else {
            let first = self.tree.paragraphs()[0];
            return self.focus(first, Some(usize::MAX), tx);
        };
        let to = match key {
            Key::Up => self.above(id),
            Key::Down => self.below(id),
            Key::Left => Some(self.tree[id].parent).filter(|&p| p != ROOT),
            _ => self.tree[id].kids.first().copied().filter(|_| !self.alone),
        };
        match to {
            Some(to) => self.focus(to, Some(usize::MAX), tx),
            None if *key == Key::Up && self.tree.is_paragraph(id) && matches!(self.page, Page::Note(_)) => self.focus_title(tx),
            None => {}
        }
    }

    fn format_key(&mut self, id: Id, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let mut raw = None;
        // A box can start a list item, or a thought's first line.
        let thought = !self.tree.is_paragraph(id);
        let Some(body) = self.tree.body(id) else { return false };
        let item = body.active_block().is_list() || (thought && body.line_of_byte(body.focus) == 0);
        let done = typing::key(body, ev, item, &mut |e| raw = Some(e.clone()));
        if done {
            // What was typed is one step and what it turned into is the next.
            if let Some(raw) = raw {
                let made = std::mem::replace(self.field(id), raw);
                self.typed(id, tx);
                *self.field(id) = made;
            }
            // A quote or some code can't share a block with a paragraph, so it gets its own.
            let moved = self.tree.settle(id);
            self.step(tx);
            if let Some(to) = moved {
                self.focus(to, None, tx);
            }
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

    /// An address pasted over some words links them. A picture, or a picture file, goes in after
    /// the block it was pasted into.
    pub fn paste(&mut self, id: Id, content: &ClipboardContent, tx: &mut Tx) -> bool {
        if let Some(image) = content.image() {
            if let Some(kept) = self.keep("png", |to| crate::vfs::write(to, image.png())) {
                self.insert_pictures(Some(id), vec![kept], tx);
            }
            return true;
        }
        let files: Vec<&PathBuf> = content.files().iter().filter(|f| picture::is_picture_file(f)).collect();
        if !files.is_empty() {
            let kept = self.keep_files(&files);
            self.insert_pictures(Some(id), kept, tx);
            return true;
        }
        let text = content.text();
        // A picture has no words of its own, so typed or pasted text goes in after it.
        if self.tree.picture(id).is_some() {
            if !text.is_empty() {
                self.beside(id, tx);
                if let Some(new) = self.me {
                    let _ = self.field(new).paste(text);
                    self.typed(new, tx);
                }
            }
            return true;
        }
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

    /// Files dropped on the window: pictures go in, and anything else opens as a page.
    pub fn dropped(&mut self, files: &[PathBuf], tx: &mut Tx) {
        let pictures: Vec<&PathBuf> = files.iter().filter(|f| picture::is_picture_file(f)).collect();
        if pictures.is_empty() {
            if let Some(path) = files.first() {
                self.go(Page::File(path.clone()), tx);
            }
            return;
        }
        let kept = self.keep_files(&pictures);
        let after = self.me;
        self.insert_pictures(after, kept, tx);
    }

    // ---- pictures ----

    /// A picture has no words to type in, so its keys are for the blocks around it: Enter and
    /// Tab make a new block after it or a thought under it, and typing starts a new paragraph.
    fn picture_key(&mut self, id: Id, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let m = ev.mods;
        let bare = !m.cmd && !m.ctrl && !m.alt && !m.logo;
        match &ev.key {
            Key::Backspace | Key::Delete if !m.cmd && !m.ctrl && !m.alt => self.delete(id, tx),
            Key::Enter if !m.alt => self.beside(id, tx),
            Key::Tab if bare && !m.shift => self.led_to(id, tx),
            Key::Up | Key::Left if bare => match self.above(id) {
                Some(to) => self.focus(to, Some(usize::MAX), tx),
                None if self.tree.is_paragraph(id) && matches!(self.page, Page::Note(_)) => self.focus_title(tx),
                None => {}
            },
            Key::Down | Key::Right if bare => {
                if let Some(to) = self.below(id) {
                    self.focus(to, Some(0), tx);
                }
            }
            Key::Text(text) if bare => {
                self.beside(id, tx);
                if let Some(new) = self.me {
                    self.field(new).insert_user(text);
                    self.typed(new, tx);
                }
            }
            _ => return false,
        }
        true
    }

    /// The folder the page is in, which its pictures are linked from.
    pub fn page_dir(&self) -> PathBuf {
        self.file(&self.page).parent().map_or_else(|| self.journal.folder.clone(), Path::to_owned)
    }

    /// The file a picture's link points to. A page that's been moved may have a link that's
    /// wrong now, so a picture is found by its name in the attachments folder too.
    pub fn picture_file(&self, src: &str) -> Option<PathBuf> {
        let here = picture::resolve(&self.page_dir(), src);
        if crate::vfs::exists(&here) {
            return Some(here);
        }
        let found = self.in_attachments(src);
        crate::vfs::exists(&found).then_some(found)
    }

    fn in_attachments(&self, src: &str) -> PathBuf {
        let name = src.rsplit('/').next().unwrap_or(src).replace("%20", " ");
        self.journal.folder.join(picture::FOLDER).join(name)
    }

    /// How big a picture is. Its header is read once.
    pub fn picture_size(&self, file: &Path) -> Option<[u32; 2]> {
        if let Some(size) = self.sizes.borrow().get(file) {
            return Some(*size);
        }
        let size = picture::size(file)?;
        self.sizes.borrow_mut().insert(file.to_owned(), size);
        Some(size)
    }

    /// Copies a picture into the attachments folder, or says why it couldn't.
    fn keep(&mut self, ext: &str, write: impl FnOnce(&Path) -> std::io::Result<()>) -> Option<PathBuf> {
        match picture::store(&self.journal.folder.join(picture::FOLDER), ext, write) {
            Ok(path) => Some(path),
            Err(e) => {
                self.say(format!("Couldn’t keep that picture: {e}."));
                None
            }
        }
    }

    fn keep_files(&mut self, files: &[&PathBuf]) -> Vec<PathBuf> {
        let mut kept = vec![];
        for &from in files {
            let ext = from.extension().and_then(|e| e.to_str()).unwrap_or("png").to_ascii_lowercase();
            kept.extend(self.keep(&ext, |to| crate::vfs::copy(from, to).map(drop)));
        }
        kept
    }

    /// Puts pictures in after `after`, or the last paragraph, one block each. An empty block takes
    /// the first, and a fresh one after them all is where typing goes on.
    fn insert_pictures(&mut self, after: Option<Id>, kept: Vec<PathBuf>, tx: &mut Tx) {
        if kept.is_empty() {
            return;
        }
        let dir = self.page_dir();
        let mut at = after.filter(|&id| self.tree.has(id)).unwrap_or_else(|| *self.tree.paragraphs().last().expect("a paragraph"));
        for (n, path) in kept.iter().enumerate() {
            let text = TextEdit::new(format!("![]({})", picture::link(&dir, path))).rich();
            if n == 0 && self.tree[at].is_blank() && self.tree[at].kids.is_empty() {
                *self.field(at) = text;
            } else {
                let (parent, place) = (self.tree[at].parent, self.tree.place(at));
                at = self.tree.add(parent, place + 1, text);
            }
        }
        let (parent, place) = (self.tree[at].parent, self.tree.place(at));
        let next = self.tree.add(parent, place + 1, blank());
        self.me = Some(next);
        self.step(tx);
        self.focus(next, Some(0), tx);
    }

    /// A picture that's moved with its page is found by name, and its link put right the next
    /// time the page is written.
    fn heal_pictures(&mut self) {
        let dir = self.page_dir();
        for id in self.tree.order() {
            let Some((alt, src)) = self.tree.picture(id).map(|(a, s)| (a.to_owned(), s.to_owned())) else { continue };
            if crate::vfs::exists(&picture::resolve(&dir, &src)) {
                continue;
            }
            let found = self.in_attachments(&src);
            if crate::vfs::exists(&found)
                && let Some(body) = self.tree.body(id)
            {
                *body = TextEdit::new(format!("![{alt}]({})", picture::link(&dir, &found))).rich();
            }
        }
    }

    // ---- links ----

    /// Whether the thought the caret is in can become a note: a thought with words in it, on a day
    /// or a titled note.
    pub fn can_make_note(&self) -> bool {
        let Some(me) = self.me.filter(|&me| self.tree.has(me)) else { return false };
        let on = match &self.page {
            Page::Day(_) => true,
            Page::Note(_) => !self.head.text.trim().is_empty(),
            Page::File(_) => false,
        };
        on && !self.tree.is_paragraph(me) && !self.tree[me].is_blank()
    }

    /// Turns the thought the caret is in, with what it led to, into a note of its own. The thought
    /// stays where it was, as a link to the note, and the note starts with a link back to here.
    pub fn make_note(&mut self, tx: &mut Tx) {
        let Some(id) = self.me.filter(|_| self.can_make_note()) else { return };
        let origin = match &self.page {
            Page::Day(d) => d.to_string(),
            _ => self.head.text.trim().to_owned(),
        };
        // Brackets can't be in a link's title, so they're left out of both.
        let title: String = self.tree[id].first_line().chars().filter(|c| !"[]".contains(*c)).collect::<String>().trim().to_owned();
        if title.is_empty() || format::wiki_len(&format!("[[{origin}]]")).is_none() {
            return self.say("Needs a first line to become a note.".into());
        }
        if !self.save() {
            return;
        }
        let folder = match &self.page {
            Page::Note(p) => p.parent().map_or(self.journal.notes_folder(), Path::to_owned),
            _ => self.journal.notes_folder(),
        };
        // Whatever the thought says after its first line stays at the top of the note.
        let body = &self.tree[id].body;
        let rest = body.text.find('\n').filter(|&i| !body.text[i..].trim().is_empty()).map(|i| slice(body, i + 1..body.text.len()));
        let mut left = self.tree.clone();
        let lead = wiki_text(&format!("{CAME_FROM}[[{origin}]]."));
        let lifted = left.lift(id, rest, lead);
        let path = journal::free(&folder, &title, None);
        let source = format!("# {title}\n\n{}", lifted.source());
        if let Err(e) = self.journal.write_page(&path, &source) {
            return self.say(format!("Couldn’t make a note of it: {e}."));
        }
        if let Some(body) = left.body(id) {
            *body = wiki_text(&format!("[[{title}]]"));
        }
        self.tree = left;
        self.heights.borrow_mut().clear();
        self.drawn.borrow_mut().clear();
        self.journal.read_path(&path);
        self.listed += 1;
        self.me = Some(id);
        self.step(tx);
        self.save();
        self.focus(id, Some(usize::MAX), tx);
        self.toast = Some(Toast { text: format!("Made “{title}” a note."), act: None, until: None });
    }

    // ---- the `[[` picker ----

    /// What was typed after the `[[` the picker is for, while the caret is still in it.
    fn link_query(&self, pick: &LinkPick) -> Option<String> {
        if !self.tree.has(pick.id) {
            return None;
        }
        if self.me != Some(pick.id) || pick.at < 2 {
            return None;
        }
        let body = &self.tree[pick.id].body;
        let (start, caret) = (pick.at - 2, body.focus);
        if body.anchor != caret || caret < pick.at || body.text.get(start..start + 2) != Some("[[") {
            return None;
        }
        let typed = &body.text[pick.at..caret];
        (!typed.contains(['[', ']', '\n'])).then(|| typed.to_owned())
    }

    /// Opens the picker after a `[[`. The brackets close themselves, with the caret between them,
    /// so a link reads as brackets and words from the first keystroke.
    fn open_link(&mut self, id: Id, at: usize) {
        if self.tree.has(id) {
            let body = self.field(id);
            if !body.text.get(at..).is_some_and(|rest| rest.starts_with("]]")) {
                body.undo_group(|e| {
                    e.set_selection(at, at);
                    e.insert("]]");
                });
                body.set_selection(at, at);
            }
        }
        let offers = self.link_offers("");
        self.link = Some(LinkPick { id, at, offers, picked: 0 });
    }

    /// Keeps the picker in step with the words typed after the brackets, or closes it when the
    /// caret has left them.
    pub fn link_look(&mut self) {
        let Some(pick) = &self.link else { return };
        let Some(typed) = self.link_query(pick) else {
            self.link = None;
            return;
        };
        let offers = self.link_offers(&typed);
        if let Some(pick) = &mut self.link {
            pick.offers = offers;
            pick.picked = 0;
        }
    }

    /// Steps down or up the picker's list.
    pub fn link_step(&mut self, down: bool) {
        let Some(pick) = &mut self.link else { return };
        let last = pick.offers.len().saturating_sub(1);
        pick.picked = if down { (pick.picked + 1).min(last) } else { pick.picked.saturating_sub(1) };
    }

    /// Points the picker at the row the pointer is over.
    pub fn link_hover(&mut self, n: usize) {
        if let Some(pick) = &mut self.link {
            pick.picked = n;
        }
    }

    /// Makes the link the picker is on. False when there's nothing to make one from.
    pub fn link_take(&mut self, tx: &mut Tx) -> bool {
        let Some(pick) = self.link.take() else { return false };
        let Some(offer) = pick.offers.get(pick.picked) else { return false };
        let Go::Link(name) = offer.go.clone() else { return false };
        let Some(caret) = self.tree.body(pick.id).map(|b| b.focus) else { return false };
        if pick.at < 2 || self.tree.body(pick.id).is_some_and(|b| b.text.get(pick.at - 2..pick.at) != Some("[[")) {
            return false;
        }
        // The brackets, whatever was typed between them and the closing pair become the link.
        let closes = self.tree.has(pick.id) && self.tree[pick.id].body.text.get(caret..caret + 2) == Some("]]");
        let end = if closes { caret + 2 } else { caret };
        self.insert_link(pick.id, pick.at - 2, end, &name, tx);
        true
    }

    /// Keys the picker takes while it's open: the arrows to step, Enter or Tab to take, Escape to
    /// leave the brackets as they were typed.
    fn link_key(&mut self, id: Id, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let Some(pick) = &self.link else { return false };
        if pick.id != id {
            return false;
        }
        let plain = !ev.mods.shift && !ev.mods.cmd && !ev.mods.ctrl && !ev.mods.alt && !ev.mods.logo;
        match &ev.key {
            Key::Escape => {
                self.link = None;
                true
            }
            Key::Text(t) if t == "]" && !self.tree[id].body.text[self.tree[id].body.focus..].starts_with("]]") => false,
            Key::Text(t) if t == "]" => {
                // The pair is already there, so this one goes past it.
                let caret = self.tree[id].body.focus;
                self.link = None;
                self.field(id).set_selection(caret + 2, caret + 2);
                self.step(tx);
                true
            }
            Key::Enter | Key::Tab if plain => self.link_take(tx),
            Key::Up | Key::Down if plain => {
                self.link_step(ev.key == Key::Down);
                true
            }
            _ => false,
        }
    }

    /// `start..end` of the block, which is a `[[` and what was typed after it, becomes a link to
    /// `name`.
    fn insert_link(&mut self, id: Id, start: usize, end: usize, name: &str, tx: &mut Tx) {
        if !self.tree.has(id) || start + 2 > end || self.tree[id].body.text.get(start..start + 2) != Some("[[") {
            return;
        }
        let body = self.field(id);
        body.set_selection(start, end);
        body.insert(&format!("[[{name}]]"));
        let caret = body.focus;
        format::link_wikis(body);
        self.step(tx);
        self.focus(id, Some(caret), tx);
    }

    /// Whether the letter just typed in `id` finished a `[[`, and where the caret is after it.
    fn opened_link(&self, id: Id) -> Option<usize> {
        let (before, now) = (self.last.tree.has(id).then(|| self.last.tree[id].body.text.len()), self.tree[id].body.text.len());
        let body = &self.tree[id].body;
        let at = body.focus;
        let ok = before.is_some_and(|b| b < now)
            && body.anchor == at
            && at >= 2
            && body.text[..at].ends_with("[[")
            && !body.text[..at - 2].ends_with('[');
        ok.then_some(at)
    }

    /// Opens the page a `[[link]]` titled `name` goes to. A name with no page yet makes a note.
    pub fn open_name(&mut self, name: &str, tx: &mut Tx) {
        if let Some(page) = self.journal.linked(name) {
            return self.go(page, tx);
        }
        let page = Page::Note(journal::free(&self.journal.notes_folder(), name, None));
        self.go(page.clone(), tx);
        if self.page == page {
            self.head = TextEdit::new(name.trim());
            self.touched(tx);
            self.carry_on(tx);
        }
    }

    /// What links to the open page. It's looked for again only once the journal has changed.
    pub fn linking(&self) -> Rc<Vec<Backlink>> {
        let key = (self.listed, self.page.clone());
        let mut cache = self.backs.borrow_mut();
        if let Some((k, v)) = &*cache
            && *k == key
        {
            return v.clone();
        }
        let found = Rc::new(self.journal.linking_to(&self.page));
        *cache = Some((key, found.clone()));
        found
    }

    // ---- pages and files ----

    fn page_of(&self, path: &Path) -> Page {
        let path = std::path::absolute(path).unwrap_or(path.to_owned());
        if path.starts_with(self.journal.notes_folder()) {
            return Page::Note(path);
        }
        let date = path.file_stem().and_then(|s| s.to_str()?.parse().ok());
        match date.filter(|_| path.parent() == Some(&self.journal.folder)) {
            Some(date) => Page::Day(date),
            None => Page::File(path),
        }
    }

    pub fn path(&self) -> PathBuf {
        self.file(&self.page)
    }

    pub fn file(&self, page: &Page) -> PathBuf {
        match page {
            Page::Day(d) => self.journal.path(*d),
            Page::Note(p) | Page::File(p) => p.clone(),
        }
    }

    fn load(&mut self, page: Page) -> bool {
        if self.journal.is_locked() {
            self.page = page;
            return false;
        }
        // The map was of the old writing.
        self.map = None;
        let before = std::mem::replace(&mut self.page, page);
        let source = match self.journal.read_page(&self.path()) {
            Ok(s) => Some(s),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => {
                self.say(format!("Couldn’t open {}: {e}.", self.path().display()));
                self.page = before;
                return false;
            }
        };
        if before != self.page {
            self.turned += 1;
        }
        let (title, body) = match (&self.page, &source) {
            (Page::Note(p), Some(s)) => journal::titled(s, p),
            (_, s) => (String::new(), s.as_deref().unwrap_or_default()),
        };
        self.head = TextEdit::new(title);
        self.retitled = false;
        self.tree = Tree::parse(body);
        self.disk = source;
        // An old file is read as thoughts, but stays as it was. Changes go to a copy.
        if let Page::File(p) | Page::Note(p) = &self.page
            && self.disk.as_deref().is_some_and(crate::tree::is_strands)
        {
            let name = format!("{} (thoughts).whorl", p.file_stem().unwrap_or_default().to_string_lossy());
            let copy = p.with_file_name(name);
            let there = crate::vfs::exists(&copy);
            let copy = if matches!(self.page, Page::Note(_)) { Page::Note(copy) } else { Page::File(copy) };
            if there {
                return self.load(copy);
            }
            self.page = copy;
            self.disk = None;
        }
        // Whatever's on disk is kept as a version, unless it's the same as the newest.
        if let Some(text) = &self.disk {
            self.keep_version(&self.path(), text, Pace::Now);
        }
        self.me = None;
        self.heights.borrow_mut().clear();
        self.drawn.borrow_mut().clear();
        self.last = self.snap();
        self.history = History::default();
        (self.dirty, self.save_at) = (false, None);
        self.find_look();
        true
    }

    /// Opens a page. Today opens ready to carry on; any other day opens to be read.
    pub fn go(&mut self, page: Page, tx: &mut Tx) {
        if self.journal.is_locked() {
            return;
        }
        // Going anywhere, even to the page that's open, leaves the map.
        self.map = None;
        if page == self.page && !self.dirty {
            if self.home {
                self.home = false;
                self.listed += 1;
            }
            return self.arrive(tx);
        }
        self.settle_on(None);
        let same = page == self.page;
        if !self.save() {
            return;
        }
        if self.home {
            self.home = false;
            self.listed += 1;
        }
        let from = self.page.clone();
        // Saving may have given this note's file another name.
        let page = if same { from.clone() } else { page };
        if self.load(page) {
            self.later = match (&from, &self.page) {
                (Page::Day(a), Page::Day(b)) => a < b,
                _ => true,
            };
            self.toast = None;
            self.seen.set((self.seen.get().0, 0.0));
            self.scroll.set(0.0);
            self.named.set(0.0);
        self.lift.set([0.0, 0.0]);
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

    /// Closes the page without going anywhere: home, with the actions and recent notes centred.
    pub fn go_home(&mut self, tx: &mut Tx) {
        if self.journal.is_locked() {
            return;
        }
        self.settle_on(None);
        if !self.save() {
            return;
        }
        self.map = None;
        self.find = None;
        self.home = true;
        self.listed += 1;
        tx.set_title("Whorl");
        tx.blur();
    }

    pub fn arrive(&mut self, tx: &mut Tx) {
        if self.journal.is_locked() {
            tx.set_title("Whorl");
            return tx.focus_when_shown(UNLOCK, false);
        }
        self.watch(tx);
        if self.home {
            self.whole = true;
            tx.set_title("Whorl");
            return tx.blur();
        }
        if matches!(self.page, Page::Note(_)) && self.source().is_empty() {
            self.focus_title(tx);
        } else if self.page == Page::Day(journal::today()) || self.tree.is_blank() {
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
            Page::Note(_) if self.head.text.trim().is_empty() => journal::UNTITLED.into(),
            Page::Note(_) => self.head.text.trim().to_owned(),
            Page::File(p) => p.file_stem().unwrap_or_default().to_string_lossy().into_owned(),
        }
    }

    /// Opens a note with its title selected, ready to rename: what the sidebar's Rename and a
    /// double-click on the note both do. Saving moves the file and rewrites links to it.
    pub fn rename_note(&mut self, page: Page, tx: &mut Tx) {
        if !matches!(page, Page::Note(_)) {
            return;
        }
        self.go(page.clone(), tx);
        if self.page == page {
            self.focus_title(tx);
            let len = self.head.text.len();
            self.head.set_selection(0, len);
        }
    }

    pub fn turn(&mut self, later: bool, tx: &mut Tx) {
        let Page::Day(date) = self.page else { return self.go(Page::Day(journal::today()), tx) };
        if let Some(to) = self.journal.beside(date, later) {
            self.go(Page::Day(to), tx);
        }
    }

    /// The page as a file. A note starts with its title.
    pub fn source(&self) -> String {
        let (title, body) = (self.head.text.trim(), self.tree.source());
        match &self.page {
            Page::Note(_) if !title.is_empty() && body.is_empty() => format!("# {title}\n"),
            Page::Note(_) if !title.is_empty() => format!("# {title}\n\n{body}"),
            _ => body,
        }
    }

    /// A note with a new title moves to a file with that name.
    fn rename(&mut self) -> std::io::Result<()> {
        let Page::Note(from) = &self.page else { return Ok(()) };
        if !self.retitled {
            return Ok(());
        }
        let folder = from.parent().map_or(self.journal.notes_folder(), Path::to_owned);
        let to = journal::free(&folder, &self.head.text, Some(from));
        if to != *from {
            let was = from.clone();
            let old = self.journal.notes.get(from).map(|n| n.name().to_owned());
            if crate::vfs::exists(from) {
                crate::vfs::rename(from, &to)?;
                history::follow(&self.journal.folder, from, &to);
            }
            if let Some(note) = self.journal.notes.remove(from) {
                self.journal.notes.insert(to.clone(), note);
            }
            self.repin(&was, &to);
            self.page = Page::Note(to);
            self.listed += 1;
            // Links to it by its old name follow it.
            let new = self.head.text.trim().to_owned();
            if let Some(old) = old.filter(|o| o != journal::UNTITLED && !o.is_empty() && !new.is_empty() && *o != new)
                && let Err(e) = self.journal.retitle(&old, &new, &self.page)
            {
                self.say(format!("Couldn’t update the links to “{new}”: {e}."));
            }
        }
        self.retitled = false;
        Ok(())
    }

    pub fn new_note(&mut self, folder: &Path, tx: &mut Tx) {
        self.settle_on(None);
        if !self.save() {
            return;
        }
        // The one that's open may still be waiting for its first word.
        let page = match &self.page {
            Page::Note(p) if self.source().is_empty() && p.parent() == Some(folder) => self.page.clone(),
            _ => Page::Note(journal::free(folder, "", None)),
        };
        if self.is_closed(folder) {
            self.set_closed(folder, false);
        }
        self.go(page, tx);
    }

    /// Deleted notes are kept in a folder of their own, so nothing written is ever lost.
    fn delete_note(&mut self, page: Page, tx: &mut Tx) {
        let open = page == self.page;
        if open {
            self.settle_on(None);
            if !self.save() {
                return;
            }
        }
        // Saving may have given this note's file another name.
        let page = if open { self.page.clone() } else { page };
        let name = if open { self.name() } else { self.called(&page) };
        let from = match &page {
            Page::Note(p) => p.clone(),
            Page::Day(d) => self.journal.path(*d),
            Page::File(_) => return,
        };
        let mut toast = None;
        if crate::vfs::exists(&from) {
            let folder = self.journal.deleted_folder();
            let to = journal::free(&folder, &from.file_stem().unwrap_or_default().to_string_lossy(), None);
            if let Err(e) = crate::vfs::create_dir_all(&folder).and_then(|()| crate::vfs::rename(&from, &to)) {
                return self.say(format!("Couldn’t delete “{name}”: {e}."));
            }
            history::follow(&self.journal.folder, &from, &to);
            // Its words still count on the day they were written.
            self.journal.read_path(&to);
            toast = Some(Toast { text: format!("Moved “{name}” to Deleted folder."), act: Some(Act::Restore { from: to, to: from.clone(), open }), until: None });
        }
        // A day stays pinned: it can be, before anything's written in it.
        match &page {
            Page::Day(d) => drop(self.journal.days.remove(d)),
            _ => {
                self.journal.notes.remove(&from);
                self.unpin(&from);
            }
        }
        self.listed += 1;
        // Deleting some other note leaves you where you were; the open one leaves you at home.
        if open {
            self.go_home(tx);
        }
        self.toast = toast;
        self.sync_after_change(tx);
    }

    fn restore(&mut self, from: &Path, to: &Path, open: bool, tx: &mut Tx) {
        let home = to.parent().map_or(self.journal.notes_folder(), Path::to_owned);
        let name = to.file_stem().unwrap_or_default().to_string_lossy();
        // A day goes back as that day, or not at all: under another name it wouldn't be one.
        let day = self.journal.day_of(to);
        if day.is_some() && crate::vfs::exists(to) {
            return self.say(format!("That day has new writing in it, so the deleted one is still in {}.", from.display()));
        }
        let to = if day.is_some() {
            to.to_owned()
        } else if crate::vfs::is_dir(from) {
            journal::free_folder(&home, &vault_name(to))
        } else {
            journal::free(&home, &name, None)
        };
        if let Err(e) = crate::vfs::create_dir_all(&home).and_then(|()| crate::vfs::rename(from, &to)) {
            return self.say(format!("Couldn’t bring it back: {e}. Still in {}.", from.display()));
        }
        history::follow(&self.journal.folder, from, &to);
        self.journal.refresh();
        self.listed += 1;
        self.sync_after_change(tx);
        if open {
            self.go(day.map_or(Page::Note(to), Page::Day), tx);
        }
    }

    /// Writes the page to its file. False when it isn't safely on disk.
    pub fn save(&mut self) -> bool {
        self.save_at = None;
        if !self.dirty {
            return true;
        }
        if let Err(e) = self.rename() {
            self.say(format!("Couldn’t rename {}: {e}.", self.path().display()));
            return false;
        }
        self.heal_pictures();
        let (path, source) = (self.path(), self.source());
        let found = match self.journal.read_page(&path) {
            Ok(s) => Some(s),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => {
                self.say(format!("Couldn’t save {}: {e}.", path.display()));
                return false;
            }
        };
        // Someone else wrote to the file since: ask before writing over them.
        if found.is_some() && found != self.disk && found.as_deref() != Some(&source) {
            let text = "Page changed by another program — changes aren’t saved.".into();
            self.toast = Some(Toast { text, act: Some(Act::Conflict), until: None });
            return false;
        }
        let done = match (source.is_empty(), &found) {
            // Nothing written, so no file to clutter the folder. What was there is kept first.
            (true, None) => Ok(()),
            (true, Some(was)) if !matches!(self.page, Page::File(_)) => {
                self.keep_version(&path, was, Pace::Now);
                crate::vfs::remove_file(&path)
            }
            _ => self.journal.write_page(&path, &source),
        };
        if let Err(e) = done {
            self.say(format!("Couldn’t save {}: {e}.", path.display()));
            return false;
        }
        if !source.is_empty() {
            self.keep_version(&path, &source, Pace::Throttled);
        }
        let text = Some(Day::of(&self.tree)).filter(|_| !source.is_empty());
        match (&self.page, text) {
            (Page::Day(d), Some(text)) => drop(self.journal.days.insert(*d, text)),
            (Page::Day(d), None) => drop(self.journal.days.remove(d)),
            (Page::Note(p), Some(text)) => {
                let title = self.head.text.trim().to_owned();
                self.journal.notes.insert(p.clone(), Note { title, text, changed: crate::vfs::now() });
            }
            (Page::Note(p), None) => drop(self.journal.notes.remove(p)),
            (Page::File(_), _) => {}
        }
        self.listed += 1;
        self.disk = Some(source).filter(|s| !s.is_empty() || matches!(self.page, Page::File(_)));
        self.dirty = false;
        true
    }

    pub fn act(&mut self, keep: bool, tx: &mut Tx) {
        match self.toast.take().and_then(|t| t.act) {
            Some(Act::Undo) => self.undo(false, tx),
            Some(Act::Restore { from, to, open }) => self.restore(&from, &to, open, tx),
            Some(Act::Restart) => self.run(Command::Restart, tx),
            Some(Act::Download) => drop(tx.open_url(update::PAGE)),
            Some(Act::Show(path)) => self.reveal(&path, tx),
            Some(Act::Conflict) if keep => {
                // The other version is kept as a note of its own, so neither is lost.
                let page = self.page.clone();
                let theirs = self.journal.read_page(&self.path()).ok();
                let copy = theirs.as_deref().filter(|t| !t.trim().is_empty()).map(|t| self.keep_copy(&page, t, "outside version")).transpose();
                match copy {
                    Err(e) => self.say(format!("Couldn’t keep the other version: {e}.")),
                    Ok(copy) => {
                        self.disk = theirs;
                        if self.save() {
                            self.say_kept("Kept your version.", copy);
                        }
                    }
                }
            }
            Some(Act::Conflict) => {
                let page = self.page.clone();
                let mine = self.source();
                let copy = if mine.trim().is_empty() { Ok(None) } else { self.keep_copy(&page, &mine, "your version").map(Some) };
                match copy {
                    Err(e) => self.say(format!("Couldn’t keep your version: {e}.")),
                    Ok(copy) => {
                        self.load(page);
                        self.arrive(tx);
                        self.say_kept("Took outside version.", copy);
                    }
                }
            }
            None => {}
        }
    }

    /// What a look for a new version found. A new one is there at the next launch anyway, so
    /// nothing interrupts for it.
    pub fn updated(&mut self, news: News) {
        let said = match news {
            News::Ready(version, program) => {
                self.update = Some(program);
                self.updates = Updates::Ready(version.clone());
                Some((format!("Whorl {version} is ready."), Act::Restart))
            }
            News::Out(version) => {
                self.updates = Updates::Out(version.clone());
                Some((format!("Whorl {version} is out."), Act::Download))
            }
            News::Current => {
                self.updates = Updates::Current;
                None
            }
            News::Failed => {
                self.updates = Updates::Failed;
                None
            }
        };
        // With the settings open, they say it where it was asked for.
        if let Some((text, act)) = said
            && self.toast.is_none()
            && !self.settings
        {
            self.toast = Some(Toast { text, act: Some(act), until: None });
        }
    }

    // ---- sync ----

    pub fn sync_server_field(&mut self) -> &mut TextEdit {
        &mut self.sync_server
    }

    pub fn sync_token_field(&mut self) -> &mut TextEdit {
        &mut self.sync_token
    }

    pub fn sync_vault_field(&mut self) -> &mut TextEdit {
        &mut self.sync_vault
    }

    /// The token as typed, kept in prefs. It's a device's, not this vault's, so it
    /// isn't in `.whorl-sync`.
    fn remember_token(&mut self) {
        let token = self.sync_token.text.trim().to_owned();
        if token != self.sync_saved_token {
            let _ = if token.is_empty() { self.prefs.remove("sync_token") } else { self.prefs.set("sync_token", &token) };
            self.sync_saved_token = token;
        }
    }

    /// The server and vault name as typed, kept in this vault's `.whorl-sync`. Pointing
    /// at another server or vault starts again there: rev and base are that place's,
    /// and a first sync keeps both sides.
    /// False when the typed vault name is one no server accepts: the saved
    /// place (rev and base) is then left alone, not cleared for a typo.
    fn apply_sync_fields(&mut self) -> bool {
        self.remember_token();
        let mut server = self.sync_server.text.trim().trim_end_matches('/').to_owned();
        if !server.is_empty() && !server.starts_with("http://") && !server.starts_with("https://") {
            server = format!("http://{server}");
        }
        let vault = self.sync_vault.text.trim().to_owned();
        let vault = if vault.is_empty() { vault_name(&self.journal.folder) } else { vault };
        if !server.is_empty() && !sync::vault_name_ok(&vault) {
            return false;
        }
        if server != self.sync_state.server || vault != self.sync_state.vault {
            self.sync_state.server = server;
            self.sync_state.vault = vault;
            self.sync_state.rev = 0;
            self.sync_state.base.clear();
            self.sync_state.last = None;
            // A sync already running is for the old place: its result must not
            // land (it would put the old server and vault back).
            if self.syncing {
                self.syncing = false;
                self.sync_gen += 1;
            }
            // The server this state was about is another one now.
            self.server_gen += 1;
            self.server_update = ServerUpdate::Unknown;
            let _ = self.sync_state.save(&self.journal.folder);
            #[cfg(target_arch = "wasm32")]
            crate::web::remember_state(&self.journal.folder);
        }
        true
    }

    /// Whether there's a server, a token and a usable vault name to sync to.
    fn sync_configured(&self) -> bool {
        self.sync_state.configured() && !self.sync_saved_token.trim().is_empty()
    }

    /// A page was deleted, brought back or moved: that goes to the other devices soon, as a
    /// save does, rather than at the next poll, so a change there doesn't meet it first.
    fn sync_after_change(&mut self, tx: &mut Tx) {
        if self.sync_configured() {
            self.schedule_sync(tx, tx.clock() + SYNC_AFTER_SAVE);
        }
    }

    /// Syncs at the next frame, which the change that asks for it brings.
    fn sync_next_frame(&mut self) {
        if self.sync_configured() {
            self.sync_at = Some(0.0);
        }
    }

    /// Syncs soon. There's a poll every frame, so soon is the next one.
    pub fn sync_soon(&mut self, tx: &mut Tx) {
        let at = tx.clock();
        self.sync_at = Some(at);
        tx.wake_at(at);
    }

    fn schedule_sync(&mut self, tx: &mut Tx, at: f64) {
        if self.sync_at.is_none_or(|t| at < t) {
            self.sync_at = Some(at);
        }
        if let Some(at) = self.sync_at {
            tx.wake_at(at);
        }
    }

    /// Syncs now, with what's in the settings fields.
    pub fn sync_now(&mut self, tx: &mut Tx) {
        if !self.apply_sync_fields() {
            self.sync_status = SyncStatus::Failed("Vault names can hold letters, numbers, spaces, - and _.".into());
            self.sync_at = None;
            return;
        }
        self.sync_at = None;
        self.start_sync(tx);
    }

    /// Starts a sync on its own thread, unless one's running, the vault is locked, or
    /// nothing's set up. What's open is saved first, so there's nothing unsaved for a
    /// file sync writes to step on: if it does change the open page, the watch reads
    /// it again, or the next save asks, as it does for any outside change.
    fn start_sync(&mut self, tx: &mut Tx) {
        self.remember_token();
        if self.syncing || self.journal.is_locked() {
            return;
        }
        if !self.sync_state.server.trim().is_empty() && !sync::vault_name_ok(&self.sync_state.vault) {
            self.sync_status = SyncStatus::Failed("Vault names can hold letters, numbers, spaces, - and _.".into());
            return;
        }
        if !self.sync_configured() {
            self.sync_status = SyncStatus::NotSet;
            return;
        }
        // The thought being written keeps the caret: a blank one isn't written anyway.
        if !self.save() {
            return;
        }
        self.syncing = true;
        self.sync_status = SyncStatus::Syncing;
        self.sync_gen += 1;
        sync::spawn(self.journal.folder.clone(), self.sync_state.clone(), self.sync_saved_token.clone(), self.sync_gen);
        let _ = tx;
    }

    /// A background sync finished. Its files are looked for the way any outside
    /// change is, so what's open is read again if it can be.
    pub fn sync_done(&mut self, tx: &mut Tx, done: sync::SyncResult) {
        if done.attempt != self.sync_gen || done.folder != self.journal.folder {
            return;
        }
        self.syncing = false;
        match done.result {
            Ok(out) => {
                let conflicts = out.conflicts.len();
                let complete = out.complete;
                self.sync_state = out.state;
                // Sync may have brought the vault's lock file in: then it's locked now.
                self.journal.notice_lock();
                self.sync_status = if complete {
                    SyncStatus::Synced(self.sync_state.last)
                } else {
                    SyncStatus::Failed("The server changed while syncing, so Whorl is syncing again.".into())
                };
                self.outside(tx);
                if conflicts > 0 && self.toast.is_none() && !self.settings {
                    self.say(if conflicts == 1 {
                        "Synced. One page changed in two places, so the other version is kept in Notes.".into()
                    } else {
                        format!("Synced. {conflicts} pages changed in two places, so the other versions are kept in Notes.")
                    });
                }
                if !complete {
                    self.schedule_sync(tx, tx.clock() + 2.0);
                }
            }
            Err(e) => {
                self.sync_status = if sync::Outcome::offline(&e) { SyncStatus::Offline } else { SyncStatus::Failed(sync_message(&e)) };
            }
        }
    }

    /// This vault's sync settings, shown in its fields. Used when another vault opens.
    fn refresh_sync_fields(&mut self) {
        self.sync_gen += 1;
        self.server_gen += 1;
        self.server_update = ServerUpdate::Unknown;
        self.syncing = false;
        self.sync_at = None;
        self.sync_server = TextEdit::new(self.sync_state.server.clone());
        self.sync_vault = TextEdit::new(self.sync_state.vault.clone());
        self.sync_token = TextEdit::new(self.sync_saved_token.clone());
        self.sync_status = if self.sync_configured() { SyncStatus::Synced(self.sync_state.last) } else { SyncStatus::NotSet };
    }

    /// Looks for a new version now, unless one's been found or it's already looking.
    pub fn check_updates(&mut self) {
        if update::can() && matches!(self.updates, Updates::Unknown | Updates::Current | Updates::Failed) {
            self.updates = Updates::Checking;
            update::look_now();
        }
    }

    /// Asks the server its version when the settings open, unless this
    /// device is already asking it something.
    pub fn check_server(&mut self) {
        if self.server_update == ServerUpdate::Checking || !self.sync_configured() {
            return;
        }
        self.server_update = ServerUpdate::Checking;
        self.server_gen += 1;
        sync::spawn_server(self.sync_state.clone(), self.sync_saved_token.clone(), self.server_gen, false);
    }

    /// Asks the server to update itself to the newest release, with what's in
    /// the settings fields. The asking runs in the background and polls: the
    /// server is briefly unreachable while it replaces itself.
    pub fn update_server_now(&mut self) {
        if !self.apply_sync_fields() {
            self.server_update = ServerUpdate::Failed("Vault names can hold letters, numbers, spaces, - and _.".into());
            return;
        }
        if !self.sync_configured() {
            self.server_update = ServerUpdate::Failed("Set up sync first — the server to update is the one in the fields above.".into());
            return;
        }
        self.server_update = ServerUpdate::Checking;
        self.server_gen += 1;
        sync::spawn_server(self.sync_state.clone(), self.sync_saved_token.clone(), self.server_gen, true);
    }

    /// A background server look/update finished.
    pub fn server_done(&mut self, done: sync::ServerResult) {
        if done.attempt != self.server_gen {
            return;
        }
        self.server_update = match done.result {
            Ok(sync::ServerOutcome::Info(info)) => {
                if info.updating {
                    ServerUpdate::Updating(info.latest.clone().unwrap_or_default())
                } else if let Some(error) = info.error {
                    ServerUpdate::Failed(server_message(&error))
                } else {
                    ServerUpdate::Known(info.version)
                }
            }
            Ok(sync::ServerOutcome::Current(version)) => ServerUpdate::Current(version),
            Ok(sync::ServerOutcome::Updated(version)) => ServerUpdate::Updated(version),
            Ok(sync::ServerOutcome::TooOld) => ServerUpdate::TooOld,
            Err(e) => ServerUpdate::Failed(server_message(&e)),
        };
    }

    /// `None` follows the system.
    pub fn set_theme(&mut self, dark: Option<bool>, tx: &mut Tx) {
        self.dark = dark;
        tx.color_motion(theme::MOVE);
        tx.set_color_scheme(match dark {
            Some(true) => rune::ColorScheme::Dark,
            Some(false) => rune::ColorScheme::Light,
            None => rune::ColorScheme::System,
        });
        let _ = match dark {
            Some(dark) => self.prefs.set("dark", &dark),
            None => self.prefs.remove("dark"),
        };
    }

    /// Keeps `text` as a version of `path`, if it's a day or a note.
    fn keep_version(&self, path: &Path, text: &str, pace: Pace) {
        if matches!(self.page, Page::Day(_) | Page::Note(_)) {
            history::keep(&self.journal, path, text, pace);
        }
    }

    fn say(&mut self, text: String) {
        self.toast = Some(Toast { text, act: None, until: None });
    }

    /// Keeps `text` as a note of its own, named after the page and `version`, in the notes folder,
    /// where it shows in the list. Returns its file.
    fn keep_copy(&mut self, page: &Page, text: &str, version: &str) -> std::io::Result<PathBuf> {
        let (name, body) = match page {
            Page::Day(d) => (journal::long(*d), text),
            Page::Note(p) | Page::File(p) => {
                let (title, body) = journal::titled(text, p);
                (if title.is_empty() { journal::UNTITLED.to_owned() } else { title }, body)
            }
        };
        let label = format!("{name} ({version})");
        let body = body.trim_start_matches(['\n', '\r']);
        let source = if body.trim().is_empty() { format!("# {label}\n") } else { format!("# {label}\n\n{body}") };
        let folder = self.journal.notes_folder();
        crate::vfs::create_dir_all(&folder)?;
        let file = journal::free(&folder, &label, None);
        self.journal.write_page(&file, &source)?;
        self.journal.refresh();
        self.listed += 1;
        Ok(file)
    }

    /// Says what was chosen, and where the version that wasn't is, if it was kept.
    fn say_kept(&mut self, what: &str, copy: Option<PathBuf>) {
        let text = match copy.and_then(|c| c.file_stem().map(|s| s.to_string_lossy().into_owned())) {
            Some(name) => format!("{what} The other is in Notes, as “{name}”."),
            None => what.to_owned(),
        };
        self.say(text);
    }

    /// Starts looking at the files for changes made outside Whorl, once there's a page to look at.
    fn watch(&mut self, tx: &mut Tx) {
        if self.check_at.is_none() {
            let at = tx.clock() + CHECK;
            self.check_at = Some(at);
            tx.wake_at(at);
        }
    }

    /// Looks for changes made outside Whorl, to this page or to the lists around it. A page with
    /// nothing unsaved is read again, or says it was deleted. One with writing that isn't saved
    /// waits: the next save finds the conflict and asks which version to keep. True when the page
    /// or a list changed.
    fn outside(&mut self, tx: &mut Tx) -> bool {
        if self.journal.is_locked() {
            return false;
        }
        let listed = self.journal.refresh();
        if listed {
            self.listed += 1;
        }
        // At home nothing is open, so the page underneath has nothing to say: it being deleted
        // (as the open note was, just now) is not a change made outside Whorl, and going to it
        // later reads it as it stands.
        if self.home {
            return listed;
        }
        if self.dirty || self.disk.as_deref().is_some_and(crate::tree::is_strands) {
            return listed;
        }
        let now = match self.journal.read_page(&self.path()) {
            Ok(text) => Some(text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            // Unreadable for now, such as while another program has it open: try again later.
            Err(_) => return listed,
        };
        if now == self.disk {
            return listed;
        }
        let name = self.name();
        if now.is_some() {
            self.reread(tx);
            self.say(format!("“{name}” changed outside Whorl."));
        } else {
            // What's written here stays on screen, and writing again makes the file again.
            self.disk = None;
            self.say(format!("“{name}” deleted outside Whorl — writing here recreates it."));
        }
        tx.animated();
        true
    }

    /// Reads the page from its file again. The caret goes back to its thought if that's still
    /// there in the same place with the same words.
    fn reread(&mut self, tx: &mut Tx) {
        let at = self.me.filter(|&me| self.tree.has(me)).and_then(|me| {
            let i = self.tree.order().iter().position(|&k| k == me)?;
            let body = &self.tree[me].body;
            Some((i, body.text.clone(), (body.anchor, body.focus)))
        });
        let page = self.page.clone();
        self.load(page);
        // Whatever has the caret elsewhere, such as the palette or a folder's name, keeps it.
        let elsewhere = self.palette.is_some() || self.naming.is_some() || self.menu.is_some();
        if let Some((i, text, (anchor, at))) = at.filter(|_| !elsewhere)
            && let Some(&id) = self.tree.order().get(i)
            && self.tree[id].body.text == text
        {
            self.focus(id, Some(at), tx);
            self.field(id).set_selection(anchor, at);
            self.caret_moved();
        }
        tx.set_title(format!("{} – Whorl", self.name()));
    }

    // ---- the vault ----

    /// Locks an encrypted vault. What's open is saved first, and taken out of memory after. False
    /// if it can't be saved, which is said, and so it stays open.
    pub fn lock(&mut self, why: Option<&'static str>, tx: &mut Tx) -> bool {
        if !self.journal.is_encrypted() || self.journal.is_locked() {
            return false;
        }
        self.settle_on(None);
        if !self.save() {
            return false;
        }
        self.journal.lock();
        self.forget_writing();
        (self.palette, self.menu, self.naming, self.vault, self.toast) = (None, None, None, None, None);
        (self.keys, self.settings, self.stats, self.alone) = (false, false, None, false);
        self.unlock = TextEdit::default();
        self.unlock_wrong = false;
        self.locked_why = why;
        self.listed += 1;
        tx.set_title("Whorl");
        tx.focus_when_shown(UNLOCK, false);
        true
    }

    /// Takes what was written out of memory, so none of it is kept while the vault is locked.
    fn forget_writing(&mut self) {
        self.tree = Tree::default();
        self.heights.borrow_mut().clear();
        self.drawn.borrow_mut().clear();
        self.me = None;
        self.head = TextEdit::default();
        self.retitled = false;
        self.last = self.snap();
        self.history = History::default();
        self.disk = None;
        (self.dirty, self.save_at) = (false, None);
    }

    /// The passphrase on the lock screen has been typed. If it's the vault's, the vault opens on
    /// the page it was on.
    pub fn unlock_now(&mut self, tx: &mut Tx) {
        let pass = std::mem::take(&mut self.unlock);
        if !self.journal.unlock(&pass.text) {
            self.unlock_wrong = true;
            return tx.focus_when_shown(UNLOCK, false);
        }
        self.unlock_wrong = false;
        self.locked_why = None;
        self.touched = tx.clock();
        self.listed += 1;
        self.turned += 1;
        let page = self.page.clone();
        self.load(page);
        self.seen.set((self.seen.get().0, 0.0));
        self.scroll.set(0.0);
        self.named.set(0.0);
        self.lift.set([0.0, 0.0]);
        self.start_noise(tx);
        self.arrive(tx);
        self.sync_soon(tx);
    }

    /// Locks an encrypted vault that hasn't been touched for a while.
    fn lock_when_idle(&mut self, now: f64, tx: &mut Tx) -> bool {
        let due = self.touched + IDLE;
        if due > now {
            tx.wake_at(due);
            return false;
        }
        // If it couldn't be saved, it waits another spell before trying again.
        if !self.lock(Some("Locked after ten minutes away."), tx) {
            self.touched = now;
            tx.wake_at(now + IDLE);
        }
        true
    }

    /// Opens the dialog to choose a passphrase and encrypt a plain vault.
    pub fn open_encrypt(&mut self, tx: &mut Tx) {
        if self.journal.is_encrypted() {
            return self.say("Already encrypted.".into());
        }
        self.palette = None;
        self.menu = None;
        self.keys = false;
        self.vault = Some(VaultDialog::Encrypt { pass: Box::default(), again: Box::default(), say: None });
        tx.focus_when_shown(PASS, false);
    }

    /// The first passphrase field of the encrypt dialog, which is nothing when it isn't open.
    pub fn pass_field(&mut self) -> &mut TextEdit {
        self.vault.as_mut().and_then(|d| match d {
            VaultDialog::Encrypt { pass, .. } => Some(pass.as_mut()),
            VaultDialog::Decrypt => None,
        }).unwrap_or(&mut self.scratch)
    }

    /// The second one, typed again to be sure.
    pub fn again_field(&mut self) -> &mut TextEdit {
        self.vault.as_mut().and_then(|d| match d {
            VaultDialog::Encrypt { again, .. } => Some(again.as_mut()),
            VaultDialog::Decrypt => None,
        }).unwrap_or(&mut self.scratch)
    }

    /// The passphrase has been typed twice. If it's a good one, the vault is encrypted with it.
    pub fn encrypt_now(&mut self, tx: &mut Tx) {
        let Some(VaultDialog::Encrypt { pass, again, .. }) = &self.vault else { return };
        let (mut passphrase, typed) = (pass.text.clone(), again.text.clone());
        let problem = if seal::too_short(&passphrase) {
            Some(format!("Use at least {} characters.", seal::SHORTEST))
        } else if passphrase != typed {
            Some("Those don’t match.".into())
        } else {
            None
        };
        if let Some(problem) = problem {
            passphrase.zeroize();
            return self.vault_say(problem);
        }
        self.settle_on(None);
        if !self.save() {
            passphrase.zeroize();
            return;
        }
        let done = self.journal.encrypt(&passphrase);
        passphrase.zeroize();
        match done {
            Ok(()) => {
                self.vault = None;
                self.touched = tx.clock();
                self.say("Encrypted. Keep the passphrase safe — there’s no reset.".into());
                if let Some(me) = self.me {
                    tx.focus_when_shown(field_key(me), false);
                }
            }
            Err(e) => self.vault_say(e),
        }
    }

    /// Opens the dialog that asks before the encryption is taken off.
    pub fn open_decrypt(&mut self, tx: &mut Tx) {
        if !self.journal.is_encrypted() {
            return self.say("Not encrypted.".into());
        }
        self.palette = None;
        self.menu = None;
        self.keys = false;
        self.vault = Some(VaultDialog::Decrypt);
        tx.blur();
    }

    /// Writes every page back as plain text, and takes the encryption off.
    pub fn decrypt_now(&mut self, tx: &mut Tx) {
        self.settle_on(None);
        if !self.save() {
            return;
        }
        self.vault = None;
        match self.journal.decrypt() {
            Ok(()) => self.say("Encryption off. Pages are plain text again.".into()),
            Err(e) => self.say(e),
        }
        if let Some(me) = self.me {
            tx.focus_when_shown(field_key(me), false);
        }
    }

    /// Says what's wrong with the passphrase in the dialog, which stays open.
    fn vault_say(&mut self, problem: String) {
        if let Some(VaultDialog::Encrypt { say, .. }) = &mut self.vault {
            *say = Some(problem);
        }
    }

    // ---- everything else ----

    pub fn open_palette(&mut self, tx: &mut Tx) {
        self.save();
        self.keys = false;
        self.find = None;
        self.stats = None;
        self.palette = Some(Palette { query: TextEdit::default(), at: 0, offers: vec![] });
        self.look();
        tx.focus_when_shown("query", false);
    }

    pub fn close_palette(&mut self, tx: &mut Tx) {
        self.palette = None;
        if let Some(me) = self.me {
            tx.focus_when_shown(field_key(me), false);
        }
    }

    /// Shows the earlier versions of the open page, the newest first, with the first one picked.
    pub fn open_versions(&mut self, tx: &mut Tx) {
        if !self.save() {
            return;
        }
        self.keys = false;
        let list = history::list(&self.journal.folder, &self.path());
        self.versions = Some(Versions { list, at: 0, lines: vec![] });
        self.select_version(0);
        tx.blur();
    }

    pub fn close_versions(&mut self, tx: &mut Tx) {
        self.versions = None;
        if let Some(me) = self.me {
            tx.focus_when_shown(field_key(me), false);
        }
    }

    /// Picks the version at `at` to look at, and works out how it differs from the page now.
    pub fn select_version(&mut self, at: usize) {
        let now = self.source();
        let Some(v) = self.versions.as_mut() else { return };
        let Some(version) = v.list.get(at) else { return };
        let text = self.journal.read_page(&version.path).unwrap_or_default();
        v.at = at;
        v.lines = history::changes(&now, &text);
    }

    /// Brings the version picked back as the page. What's there now is kept as a version first,
    /// and the change can be undone like any other.
    pub fn bring_back(&mut self, tx: &mut Tx) {
        if !self.save() {
            return;
        }
        let Some(version) = self.versions.take().and_then(|v| v.list.get(v.at).cloned()) else { return };
        let text = match self.journal.read_page(&version.path) {
            Ok(text) => text,
            Err(e) => return self.say(format!("Couldn’t open that version: {e}.")),
        };
        self.keep_version(&self.path(), &self.source(), Pace::Now);
        let (title, body) = match &self.page {
            Page::Note(p) => {
                let (title, body) = journal::titled(&text, p);
                (title, body.to_owned())
            }
            _ => (String::new(), text),
        };
        self.head = TextEdit::new(title);
        self.retitled = true;
        self.tree = Tree::parse(&body);
        self.heights.borrow_mut().clear();
        self.drawn.borrow_mut().clear();
        self.me = None;
        self.record(tx);
        self.toast = Some(Toast { text: format!("Brought back the version from {}.", history::label(&version.when)), act: Some(Act::Undo), until: None });
        tx.blur();
    }

    /// What the palette offers for what's typed in it.
    fn offers(&self, typed: &str) -> Vec<Offer> {
        let mut commands = vec![Command::New, Command::Today, Command::Home, Command::NewFolder, Command::Folder, Command::Alone, Command::Fold, Command::Map, Command::VaultMap, Command::Sidebar, Command::Dark, Command::Spelling, Command::Bigger, Command::Smaller, Command::Find, Command::Stats, Command::Keys, Command::Settings, Command::Reveal, Command::Updates, Command::SyncNow, Command::UpdateServer];
        if update::can() && self.update.is_none() {
            commands.push(Command::Check);
        }
        if self.update.is_some() {
            commands.insert(0, Command::Restart);
        }
        if self.journal.is_encrypted() {
            commands.extend([Command::Lock, Command::Decrypt]);
        } else {
            commands.push(Command::Encrypt);
        }
        if matches!(self.page, Page::Day(_) | Page::Note(_)) {
            commands.splice(1..1, [Command::Table, Command::Footnote]);
        }
        if matches!(self.page, Page::Note(_)) || (matches!(self.page, Page::Day(_)) && crate::vfs::exists(&self.path())) {
            commands.push(Command::Delete);
        }
        if pinnable(&self.page) {
            commands.push(Command::Pin);
        }
        if !self.tree.is_blank() {
            #[cfg(not(target_arch = "wasm32"))]
            commands.extend([Command::ExportPdf, Command::ExportHtml, Command::Print]);
            #[cfg(target_arch = "wasm32")]
            commands.push(Command::ExportHtml);
        }
        if matches!(self.page, Page::Day(_) | Page::Note(_)) {
            commands.push(Command::History);
        }
        if self.can_make_note() {
            commands.push(Command::MakeNote);
        }
        let Some(q) = Query::new(typed) else {
            let notes = self.journal.recent_notes().into_iter().map(|n| Page::Note(n.0.clone())).filter(|p| *p != self.page).take(3);
            let days = self.journal.days.keys().rev().map(|&d| Page::Day(d)).filter(|p| *p != self.page).take(3);
            let open = notes.chain(days).map(|p| Offer { label: self.called(&p), go: Go::Open(p), marks: vec![] });
            return open.chain(commands.into_iter().map(|c| Offer { go: Go::Run(c), label: c.label(self).into(), marks: vec![] })).collect();
        };
        let picks: Vec<_> = self.picks().into_iter().filter(|p| p.0 == q.folded() || (q.folded().chars().count() >= 3 && p.0.starts_with(q.folded()))).collect();
        let picked = |page: &Page| {
            let id = self.journal.id(page);
            picks.iter().filter(|p| p.1 == id).map(|p| p.2).max().unwrap_or(0)
        };
        // A typo is only forgiven when nothing matches without one.
        let look = |typos| {
            let found = self.journal.search(&q, typos, &picked);
            let mut runs: Vec<_> = commands.iter().filter_map(|&c| Some((c, search::name(&q, &search::Field::new(c.label(self)), c.also(), false, typos)?))).collect();
            runs.sort_by(|a, b| b.1.quality.total_cmp(&a.1.quality));
            (found, runs)
        };
        let (mut found, mut runs) = look(false);
        if !found.iter().flatten().any(|h| h.strong) && !runs.iter().any(|r| r.1.strong) {
            (found, runs) = look(true);
        }
        let mut out = vec![];
        let date = journal::named(q.folded());
        if let Some(d) = date {
            out.push(Offer { go: Go::Open(Page::Day(d)), label: journal::long(d), marks: vec![] });
        }
        // The group with the best match comes first. Only a command called exactly this can come
        // before writing that says it.
        let mut groups: Vec<(u8, Vec<Offer>)> = vec![];
        for (hits, most) in found.into_iter().zip([10, 40, 5]) {
            let best = hits.iter().map(|h| search::class(h.quality).min(2)).max().unwrap_or(0);
            let shown = hits.into_iter().filter(|h| h.block.is_some() || date.is_none_or(|d| h.page != Page::Day(d))).take(most);
            groups.push((best, shown.map(|h| {
                let go = match h.block {
                    Some((i, at)) => Go::Block(h.page, i, at.end),
                    None => Go::Open(h.page),
                };
                Offer { go, label: h.label, marks: h.marks }
            }).collect()));
        }
        // One that only goes by another name comes after what's called this.
        let best = runs.iter().map(|r| search::class(if r.1.marks.is_empty() { r.1.quality.min(0.65) } else { r.1.quality })).max().unwrap_or(0);
        groups.push((best, runs.into_iter().map(|(c, m)| Offer { go: Go::Run(c), label: c.label(self).into(), marks: m.marks }).collect()));
        groups.sort_by_key(|g| std::cmp::Reverse(g.0));
        out.extend(groups.into_iter().flat_map(|g| g.1));
        out
    }

    /// The pages a `[[link]]` can go to: what's typed, found as the palette would find it, or else
    /// the latest notes and days. A name with no page yet makes a note when it's followed.
    fn link_offers(&self, typed: &str) -> Vec<Offer> {
        let typed = typed.trim();
        let Some(q) = Query::new(typed) else {
            let notes = self.journal.recent_notes().into_iter().take(5).map(|(_, n)| Offer { go: Go::Link(n.name().to_owned()), label: n.name().to_owned(), marks: vec![] });
            let days = self.journal.days.keys().rev().take(3).map(|d| Offer { go: Go::Link(d.to_string()), label: journal::long(*d), marks: vec![] });
            return notes.chain(days).collect();
        };
        let [titles, _, days] = self.journal.search(&q, false, &|_| 0);
        let mut out = vec![];
        let exact = |t: &str| search::fold(t) == search::fold(typed);
        for hit in titles.iter().filter(|h| !h.label.is_empty()) {
            out.push(Offer { go: Go::Link(hit.label.clone()), label: hit.label.clone(), marks: hit.marks.clone() });
        }
        for hit in days.iter().take(3) {
            if let Page::Day(d) = hit.page {
                out.push(Offer { go: Go::Link(d.to_string()), label: journal::long(d), marks: hit.marks.clone() });
            }
        }
        if !out.iter().any(|o| matches!(&o.go, Go::Link(t) if exact(t))) {
            out.push(Offer { go: Go::Link(typed.to_owned()), label: format!("New note “{typed}”"), marks: vec![] });
        }
        out
    }

    /// Looks again, after the query changed.
    pub fn look(&mut self) {
        if let Some(p) = &self.palette {
            let offers = self.offers(&p.query.text);
            if let Some(p) = &mut self.palette {
                (p.offers, p.at) = (offers, 0);
            }
        }
    }

    /// What was searched for, the page chosen for it, and when. The same search finds it first.
    fn picks(&self) -> Vec<(String, String, i64)> {
        let now = jiff::Timestamp::now().as_second();
        let mut all: Vec<(String, String, i64)> = self.prefs.get("picks").unwrap_or_default();
        all.retain(|p| now - p.2 < PICKED);
        all
    }

    fn pick(&mut self, page: &Page) {
        let Some(q) = self.palette.as_ref().and_then(|p| Query::new(&p.query.text)) else { return };
        let (query, id) = (q.folded().to_owned(), self.journal.id(page));
        let mut all = self.picks();
        all.retain(|p| (&p.0, &p.1) != (&query, &id));
        all.insert(0, (query, id, jiff::Timestamp::now().as_second()));
        all.truncate(PICKS);
        let _ = self.prefs.set("picks", &all);
    }

    pub fn called(&self, page: &Page) -> String {
        match page {
            Page::Day(d) => journal::name(*d),
            Page::Note(p) | Page::File(p) => self.journal.notes.get(p).map_or(journal::UNTITLED, |n| n.name()).to_owned(),
        }
    }

    pub fn choose(&mut self, go: Go, tx: &mut Tx) {
        if let Go::Open(page) | Go::Block(page, ..) = &go {
            self.pick(page);
        }
        self.palette = None;
        match go {
            Go::Link(name) => self.open_name(&name, tx),
            Go::Open(page) => self.go(page, tx),
            Go::Block(page, i, at) => {
                self.go(page.clone(), tx);
                if self.page == page
                    && let Some(&id) = self.tree.order().get(i)
                {
                    self.focus(id, Some(at), tx);
                    tx.scroll_center(here_key(id));
                }
            }
            Go::Run(c) => self.run(c, tx),
        }
    }

    // ---- the map ----

    /// Shows a map of this page, or of the whole vault, in place of the page. The writing is saved
    /// first, so the map is of what's there.
    pub fn open_map(&mut self, scope: map::Scope, tx: &mut Tx) {
        if !self.save() {
            return;
        }
        self.keys = false;
        self.palette = None;
        self.find = None;
        self.map = Some(self.build_map(scope));
        self.home = false;
        // Typing waits until the map's closed. The caret comes back to the thought it was in.
        tx.blur();
    }

    /// Switches between the page and the vault, without closing the map.
    pub fn map_scope(&mut self, scope: map::Scope) {
        self.map = Some(self.build_map(scope));
    }

    fn build_map(&self, scope: map::Scope) -> map::Map {
        match scope {
            map::Scope::Page => map::page(&self.tree, &self.page),
            map::Scope::Vault => map::vault(&self.journal),
        }
    }

    pub fn close_map(&mut self, tx: &mut Tx) {
        self.map = None;
        if let Some(me) = self.me.filter(|&me| self.tree.has(me)) {
            tx.focus_when_shown(field_key(me), false);
        }
    }

    // ---- find and replace ----

    /// Opens the find bar, or brings it to the front. What's selected in the writing is what it
    /// looks for, as in most editors. With `replace`, the row for replacing shows too.
    pub fn open_find(&mut self, replace: bool, tx: &mut Tx) {
        self.palette = None;
        self.map = None;
        self.keys = false;
        let picked = match self.find {
            Some(_) => None,
            None => self.me.filter(|&me| self.tree.has(me)).map(|me| self.tree[me].body.selected().to_owned()).filter(|s| !s.is_empty() && !s.contains('\n')),
        };
        let f = self.find.get_or_insert_with(|| Find { query: TextEdit::default(), with: TextEdit::default(), replacing: false, hits: vec![], at: None });
        f.replacing |= replace;
        if let Some(text) = picked {
            f.query = TextEdit::new(text);
        }
        let len = f.query.text.len();
        f.query.set_selection(0, len);
        self.find_look();
        self.find_nearest();
        self.reveal_hit(tx);
        tx.focus_when_shown(if replace { REPLACE } else { FIND }, false);
    }

    /// Closes the find bar. The caret goes back to the match it was on, which stays selected.
    pub fn close_find(&mut self, tx: &mut Tx) {
        self.find = None;
        if let Some(me) = self.me.filter(|&me| self.tree.has(me)) {
            tx.focus_when_shown(field_key(me), false);
        }
    }

    pub fn find_query(&mut self) -> &mut TextEdit {
        self.find.as_mut().map_or(&mut self.scratch, |f| &mut f.query)
    }

    pub fn find_with(&mut self) -> &mut TextEdit {
        self.find.as_mut().map_or(&mut self.scratch, |f| &mut f.with)
    }

    /// What's looked for has changed, so the match nearest the caret is the current one.
    pub fn find_typed(&mut self, tx: &mut Tx) {
        self.find_look();
        self.find_nearest();
        self.reveal_hit(tx);
    }

    pub fn toggle_replace(&mut self, tx: &mut Tx) {
        let Some(f) = &mut self.find else { return };
        f.replacing = !f.replacing;
        tx.focus_when_shown(if f.replacing { REPLACE } else { FIND }, false);
    }

    /// Steps to the next or the previous match, and shows it.
    pub fn step_find(&mut self, forward: bool, tx: &mut Tx) {
        let Some(f) = &mut self.find else { return };
        let n = f.hits.len();
        if n == 0 {
            return;
        }
        f.at = Some(match f.at {
            Some(i) if forward => (i + 1) % n,
            Some(i) => (i + n - 1) % n,
            None if forward => 0,
            None => n - 1,
        });
        self.reveal_hit(tx);
    }

    /// Replaces the current match, and shows the one after it.
    pub fn replace_here(&mut self, tx: &mut Tx) {
        let Some(f) = &self.find else { return };
        let Some((id, r)) = f.at.and_then(|i| f.hits.get(i)).cloned() else { return };
        let with = f.with.text.clone();
        if !self.tree.has(id) {
            return;
        }
        let after = r.start + with.len();
        self.replace_in(id, r, &with);
        self.step(tx);
        self.find_from(id, after);
        self.reveal_hit(tx);
    }

    /// Replaces every match, as one step that undo takes back.
    pub fn replace_all(&mut self, tx: &mut Tx) {
        let Some(f) = &self.find else { return };
        let (hits, with) = (f.hits.clone(), f.with.text.clone());
        if hits.is_empty() {
            return;
        }
        // Last first, so the places still to change are where they were.
        for (id, r) in hits.iter().rev() {
            if self.tree.has(*id) {
                self.replace_in(*id, r.clone(), &with);
            }
        }
        self.step(tx);
        let n = hits.len();
        self.toast = Some(Toast { text: format!("Replaced {n} {}.", if n == 1 { "match" } else { "matches" }), act: Some(Act::Undo), until: None });
    }

    fn replace_in(&mut self, id: Id, r: std::ops::Range<usize>, with: &str) {
        let body = self.field(id);
        body.set_selection(r.start, r.end);
        body.insert(with);
    }

    /// Shows the current match: its block is open and lit, the page scrolls to it, and the match
    /// is selected there. The caret stays in the find bar.
    fn reveal_hit(&mut self, tx: &mut Tx) {
        let Some((id, r)) = self.find.as_ref().and_then(|f| f.at.and_then(|i| f.hits.get(i))).cloned() else { return };
        if !self.tree.has(id) {
            return;
        }
        self.alone &= self.tree.is_paragraph(id);
        self.settle_on(Some(id));
        self.field(id).set_selection(r.start, r.end);
        self.caret_moved();
        tx.scroll_into_view(here_key(id));
        self.slide(id, tx);
    }

    /// Looks through every block again, keeping the current match if there's still one.
    fn find_look(&mut self) {
        let Some(f) = &self.find else { return };
        let needle = search::folded_needle(&f.query.text);
        let mut hits = vec![];
        for id in self.tree.order() {
            for r in search::occurrences_of(&needle, &self.tree[id].body.text) {
                hits.push((id, r));
            }
        }
        let Some(f) = &mut self.find else { return };
        f.at = match hits.len() {
            0 => None,
            n => Some(f.at.unwrap_or(0).min(n - 1)),
        };
        f.hits = hits;
    }

    /// The first match at or after `at` in block `id`, in reading order, or the first one there is.
    fn find_from(&mut self, id: Id, at: usize) {
        let ranks: HashMap<Id, usize> = self.tree.order().into_iter().enumerate().map(|(n, id)| (id, n)).collect();
        let rank = |k: &Id| ranks.get(k).copied().unwrap_or(0);
        let here = (rank(&id), at);
        let Some(f) = &mut self.find else { return };
        f.at = f.hits.iter().position(|(k, r)| (rank(k), r.start) >= here).or((!f.hits.is_empty()).then_some(0));
    }

    fn find_nearest(&mut self) {
        let id = self.me.filter(|&me| self.tree.has(me)).unwrap_or(ROOT);
        self.find_from(id, 0);
    }

    /// The matches in block `id`, and whether each is the current one.
    pub fn find_marks(&self, id: Id) -> Vec<(std::ops::Range<usize>, bool)> {
        let Some(f) = &self.find else { return vec![] };
        f.hits.iter().enumerate().filter(|(_, (k, _))| *k == id).map(|(i, (_, r))| (r.clone(), f.at == Some(i))).collect()
    }

    // ---- pins ----

    fn vault_key(&self) -> String {
        self.journal.folder.to_string_lossy().into_owned()
    }

    /// Where a path is kept in the pins: from the vault's folder, the way a page's id is.
    fn relative(&self, path: &Path) -> PathBuf {
        path.strip_prefix(&self.journal.folder).unwrap_or(path).to_path_buf()
    }

    /// The ids of the pages pinned in this vault, in the order they were pinned.
    fn pin_ids(&self) -> Vec<String> {
        let all: BTreeMap<String, Vec<String>> = self.prefs.get("pins").unwrap_or_default();
        all.get(&self.vault_key()).cloned().unwrap_or_default()
    }

    fn set_pins(&mut self, mut all: BTreeMap<String, Vec<String>>) {
        all.retain(|_, ids| !ids.is_empty());
        let _ = self.prefs.set("pins", &all);
        self.listed += 1;
    }

    /// The pinned pages that are still there, in the order they were pinned.
    pub fn pinned(&self) -> Vec<Page> {
        self.pin_ids().iter().filter_map(|id| self.page_of_id(id)).collect()
    }

    fn page_of_id(&self, id: &str) -> Option<Page> {
        if let Ok(date) = id.parse() {
            return Some(Page::Day(date));
        }
        let path = self.journal.folder.join(id);
        self.journal.notes.contains_key(&path).then_some(Page::Note(path))
    }

    pub fn is_pinned(&self, page: &Page) -> bool {
        let id = self.journal.id(page);
        self.pin_ids().contains(&id)
    }

    /// The page the open menu is about, if it's about one.
    pub fn menu_page(&self) -> Option<Page> {
        on_page(&self.menu.as_ref()?.on, &self.page)
    }

    /// Pins the page to the top of the sidebar, or takes it off again.
    pub fn toggle_pin(&mut self, page: &Page) {
        if !pinnable(page) {
            return;
        }
        let id = self.journal.id(page);
        let mut all: BTreeMap<String, Vec<String>> = self.prefs.get("pins").unwrap_or_default();
        let mine = all.entry(self.vault_key()).or_default();
        match mine.iter().position(|p| *p == id) {
            Some(at) => drop(mine.remove(at)),
            None => mine.push(id),
        }
        self.set_pins(all);
    }

    /// A note or folder has moved, so what was pinned in it is pinned where it is now.
    fn repin(&mut self, from: &Path, to: &Path) {
        let (from, to) = (self.relative(from), self.relative(to));
        let mut all: BTreeMap<String, Vec<String>> = self.prefs.get("pins").unwrap_or_default();
        let Some(ids) = all.get_mut(&self.vault_key()) else { return };
        for id in ids.iter_mut() {
            if let Ok(rest) = Path::new(id.as_str()).strip_prefix(&from) {
                *id = if rest.as_os_str().is_empty() { to.clone() } else { to.join(rest) }.to_string_lossy().into_owned();
            }
        }
        self.set_pins(all);
    }

    /// A note or folder has gone, and nothing in it stays pinned.
    fn unpin(&mut self, gone: &Path) {
        let gone = self.relative(gone);
        let mut all: BTreeMap<String, Vec<String>> = self.prefs.get("pins").unwrap_or_default();
        if let Some(ids) = all.get_mut(&self.vault_key()) {
            ids.retain(|id| !Path::new(id).starts_with(&gone));
        }
        self.set_pins(all);
    }

    // ---- export and print ----

    /// The page's title, and the small line over it, as a file has them.
    fn heading(&self) -> (String, &'static str) {
        match &self.page {
            Page::Day(d) => (journal::long(*d), "Journal"),
            Page::Note(_) => (self.name(), "Note"),
            Page::File(_) => (self.name(), ""),
        }
    }

    /// Asks where to put the page, as a file of `format`, and writes it there.
    fn export_page(&mut self, format: Format, _tx: &mut Tx) {
        let (title, kicker) = self.heading();
        let bytes = export::render(format, &title, kicker, &self.tree);
        let stem = match &self.page {
            Page::Day(d) => d.to_string(),
            _ => journal::safe(&title),
        };
        // A browser has no save dialog: HTML is offered as a download, and PDF (which a
        // desktop makes through Ghostscript) isn't offered at all.
        #[cfg(target_arch = "wasm32")]
        {
            if format == Format::Pdf {
                return self.say("PDF export isn’t available in the browser. Export HTML instead.".into());
            }
            let name = format!("{stem}.{}", format.ext());
            crate::web::download(&name, &bytes);
            self.toast = Some(Toast { text: format!("Exported “{name}”."), act: None, until: None });
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let mut options = rune::FileDialogOptions::new();
            options.title = format!("Export as {}", format.name());
            options.file_name = Some(format!("{stem}.{}", format.ext()));
            options.directory = self.prefs.get::<PathBuf>("exported").filter(|d| crate::vfs::is_dir(d));
            let options = options.filter(format.name(), &[format.ext()]);
            _tx.save_file(options, move |s: &mut App, answer, _| match answer {
                Ok(Some(path)) => s.exported(&path, &bytes),
                Ok(None) => {}
                Err(e) => s.say(format!("Couldn’t show the save dialog: {e}.")),
            });
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn exported(&mut self, path: &Path, bytes: &[u8]) {
        if let Err(e) = crate::vfs::write(path, bytes) {
            return self.say(format!("Couldn’t export to {}: {e}.", path.display()));
        }
        if let Some(dir) = path.parent() {
            let _ = self.prefs.set("exported", &dir);
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        self.toast = Some(Toast { text: format!("Exported “{name}”."), act: Some(Act::Show(path.to_owned())), until: None });
    }

    /// Sends the page to the system's print dialog, as a PDF.
    fn print_page(&mut self) {
        #[cfg(target_arch = "wasm32")]
        {
            return self.say("Printing isn’t available in the browser. Export HTML instead.".into());
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let (title, kicker) = self.heading();
            let bytes = export::render(Format::Pdf, &title, kicker, &self.tree);
            match rune::PrintJob::pdf(bytes).job_name(title.clone()).print() {
                Ok(rune::PrintOutcome::Unsupported) => self.say("Printing isn’t set up here. Export a PDF instead.".into()),
                Ok(_) => {}
                Err(e) => self.say(format!("Couldn’t print “{title}”: {e}.")),
            }
        }
    }

    // ---- the sidebar ----

    pub fn open_menu(&mut self, on: On, x: f32, y: f32, tx: &mut Tx) {
        // Saving may give the open note's file another name.
        let here = on == On::Page(self.page.clone());
        self.save();
        let on = if here { On::Page(self.page.clone()) } else { on };
        let items = match &on {
            On::Page(page) => {
                let exists = crate::vfs::exists(&self.file(page));
                let mut items = match (page, exists) {
                    (Page::Note(_), true) => vec![Item::Rename, Item::Move, Item::Copy, Item::History, Item::Reveal, Item::Delete],
                    (Page::Note(_), false) => vec![Item::Rename, Item::Delete],
                    (Page::Day(_), true) => vec![Item::Copy, Item::History, Item::Reveal, Item::Delete],
                    // An empty day has no file, but it can still be deleted (it closes it).
                    (Page::Day(_), false) => vec![Item::Delete],
                    (_, true) => vec![Item::Copy, Item::Reveal],
                    _ => vec![],
                };
                // A day can be pinned before anything's written in it. A file from elsewhere can't.
                if pinnable(page) {
                    items.insert(usize::from(matches!(page, Page::Note(_)) && !items.is_empty()), Item::Pin);
                }
                // Nothing's been written, so there's nothing to do with it.
                if items.is_empty() {
                    return;
                }
                items
            }
            On::Writing => {
                let mut items = vec![];
                if pinnable(&self.page) {
                    items.push(Item::Pin);
                }
                // Blank writing has nothing to print or export.
                if !self.tree.is_blank() {
                    #[cfg(not(target_arch = "wasm32"))]
                    items.extend([Item::Print, Item::ExportPdf, Item::ExportHtml, Item::Copy]);
                    #[cfg(target_arch = "wasm32")]
                    items.extend([Item::ExportHtml, Item::Copy]);
                }
                if crate::vfs::exists(&self.path()) {
                    items.push(Item::Reveal);
                }
                if items.is_empty() {
                    return;
                }
                items
            }
            On::Folder(_) => vec![Item::NewNote, Item::Rename, Item::Reveal, Item::Delete],
            On::Vaults => {
                let vaults = self.vaults();
                let many = vaults.len() > 1;
                let items = vaults.into_iter().map(Item::Vault).chain([Item::OpenVault, Item::Reveal]);
                items.chain(many.then_some(Item::Forget)).collect()
            }
            On::Sort => vec![Item::ByName(false), Item::ByName(true)],
        };
        let back = tx.focused().map(str::to_owned);
        self.menu = Some(Menu { on, x, y, items, at: None, back });
    }

    pub fn close_menu(&mut self, tx: &mut Tx) {
        if let Some(back) = self.menu.take().and_then(|m| m.back) {
            tx.focus_when_shown(back, false);
        }
    }

    pub fn pick_item(&mut self, item: Item, tx: &mut Tx) {
        if item == Item::Move {
            let mut folders = vec![self.journal.notes_folder()];
            folders.extend(self.journal.folders.iter().cloned());
            if let Some(m) = &mut self.menu
                && let On::Page(Page::Note(p)) = &m.on
            {
                folders.retain(|f| p.parent() != Some(f));
                (m.items, m.at) = (folders.into_iter().map(Item::To).chain([Item::NewFolder]).collect(), None);
            }
            return;
        }
        let Some(on) = self.menu.as_ref().map(|m| m.on.clone()) else { return };
        self.close_menu(tx);
        match (item, on) {
            (Item::Pin, on) => {
                if let Some(page) = on_page(&on, &self.page) {
                    self.toggle_pin(&page);
                }
            }
            (Item::Print, _) => self.print_page(),
            (Item::ExportPdf, _) => self.export_page(Format::Pdf, tx),
            (Item::ExportHtml, _) => self.export_page(Format::Html, tx),
            (Item::Copy, On::Writing) => tx.copy(self.source()),
            (Item::Reveal, On::Writing) => self.reveal(&self.path(), tx),
            (Item::Rename, On::Page(page)) => self.rename_note(page, tx),
            (Item::Rename, On::Folder(folder)) => self.name_folder(Some(folder), None, tx),
            (Item::NewFolder, On::Page(page)) => self.name_folder(None, Some(page), tx),
            (Item::To(folder), On::Page(page)) => self.move_note(page, &folder),
            (Item::History, On::Page(page)) => {
                if self.page != page {
                    self.go(page.clone(), tx);
                }
                if self.page == page {
                    self.open_versions(tx);
                }
            }
            (Item::Copy, On::Page(page)) if page == self.page => tx.copy(self.source()),
            (Item::Copy, On::Page(page)) => match self.journal.read_page(&self.file(&page)) {
                Ok(source) => tx.copy(source),
                Err(e) => self.say(format!("Couldn’t copy “{}”: {e}.", self.called(&page))),
            },
            (Item::Reveal, On::Page(page)) => self.reveal(&self.file(&page), tx),
            (Item::Reveal, On::Folder(folder)) => self.reveal(&folder, tx),
            (Item::Reveal, On::Vaults) => self.reveal(&self.journal.folder.clone(), tx),
            (Item::Delete, On::Page(page)) => self.delete_note(page, tx),
            (Item::Delete, On::Folder(folder)) => self.delete_folder(&folder, tx),
            (Item::NewNote, On::Folder(folder)) => self.new_note(&folder, tx),
            (Item::Vault(folder), _) => self.open_vault(folder, tx),
            (Item::ByName(on), _) => self.sort_by_name(on),
            (Item::OpenVault, _) => self.run(Command::Folder, tx),
            (Item::Forget, _) => {
                let gone = self.journal.folder.clone();
                if let Some(next) = self.vaults().into_iter().find(|v| *v != gone) {
                    self.open_vault(next, tx);
                    if self.journal.folder != gone {
                        let left: Vec<PathBuf> = self.vaults().into_iter().filter(|v| *v != gone).collect();
                        let _ = self.prefs.set("vaults", &left);
                    }
                }
            }
            _ => {}
        }
    }

    /// Every vault there is to open, by name. A vault is a folder with a journal and notes in it.
    pub fn vaults(&self) -> Vec<PathBuf> {
        let mut all: Vec<PathBuf> = self.prefs.get("vaults").unwrap_or_default();
        all.retain(|v| crate::vfs::is_dir(v) && *v != self.journal.folder);
        all.push(self.journal.folder.clone());
        all.sort_by_key(|v| vault_name(v).to_lowercase());
        all
    }

    pub fn open_vault(&mut self, folder: PathBuf, tx: &mut Tx) {
        if folder == self.journal.folder {
            return;
        }
        if !crate::vfs::is_dir(&folder) {
            return self.say(format!("“{}” isn’t there any more.", folder.display()));
        }
        self.settle_on(None);
        if !self.save() {
            return;
        }
        let mut vaults = self.vaults();
        vaults.retain(|v| *v != folder);
        vaults.push(folder.clone());
        let _ = self.prefs.set("vaults", &vaults);
        let _ = self.prefs.set("folder", &folder);
        self.journal = Journal::open(folder);
        self.sync_state = SyncState::load(&self.journal.folder);
        self.refresh_sync_fields();
        self.listed += 1;
        self.toast = None;
        self.naming = None;
        self.vault = None;
        self.forget_writing();
        self.locked_why = None;
        // The same day in another vault is another page.
        self.turned += 1;
        self.load(Page::Day(journal::today()));
        self.seen.set((self.seen.get().0, 0.0));
        self.scroll.set(0.0);
        self.named.set(0.0);
        self.lift.set([0.0, 0.0]);
        self.start_noise(tx);
        self.arrive(tx);
    }

    pub fn list_moved(&mut self, tx: &mut Tx) {
        let at = tx.clock() + STILL;
        self.line_up = Some(at);
        tx.wake_at(at);
    }

    pub fn is_closed(&self, folder: &Path) -> bool {
        self.closed.iter().any(|c| c == folder)
    }

    /// Opens or closes a folder in the sidebar.
    pub fn set_closed(&mut self, folder: &Path, closed: bool) {
        self.closed.retain(|c| c != folder);
        if closed {
            self.closed.push(folder.to_owned());
        }
        self.listed += 1;
        let _ = self.prefs.set("closed", &self.closed);
    }

    /// Starts naming a folder: an old one, or a new one to put `note` in.
    pub fn name_folder(&mut self, folder: Option<PathBuf>, note: Option<Page>, tx: &mut Tx) {
        let mut name = TextEdit::new(folder.as_deref().map(vault_name).unwrap_or_default());
        let len = name.text.len();
        name.set_selection(0, len);
        self.naming = Some(Naming { folder, note, name });
        self.palette = None;
        if !self.sidebar {
            self.run(Command::Sidebar, tx);
        }
        tx.focus_when_shown(NAMING, false);
        tx.scroll_into_view(NAMING);
    }

    pub fn naming(&mut self) -> &mut TextEdit {
        self.naming.as_mut().map_or(&mut self.scratch, |n| &mut n.name)
    }

    /// The name's been typed, or nothing was.
    pub fn named_folder(&mut self, keep: bool) {
        let Some(Naming { folder, note, name }) = self.naming.take() else { return };
        self.listed += 1;
        if !keep || name.text.trim().is_empty() {
            return;
        }
        let name = journal::safe(&name.text);
        let Some(was) = folder else {
            let new = self.journal.notes_folder().join(&name);
            // Its marker, so the folder syncs while it's empty.
            if let Err(e) = crate::vfs::create_dir_all(&new).and_then(|()| crate::vfs::write(new.join(sync::FOLDER_MARK), b"")) {
                return self.say(format!("Couldn’t make “{name}”: {e}."));
            }
            self.journal.folders.insert(new.clone());
            self.sync_next_frame();
            if let Some(note) = note {
                self.move_note(note, &new);
            }
            return;
        };
        let to = was.with_file_name(&name);
        if to == was || !self.save() {
            return;
        }
        // Only the case may be changing, which some systems say is there already.
        if crate::vfs::exists(&to) && crate::vfs::canonicalize(&to).ok() != crate::vfs::canonicalize(&was).ok() {
            return self.say(format!("Folder “{name}” already exists."));
        }
        if let Err(e) = crate::vfs::rename(&was, &to) {
            return self.say(format!("Couldn’t rename “{}”: {e}.", vault_name(&was)));
        }
        self.repin(&was, &to);
        history::follow(&self.journal.folder, &was, &to);
        if let Page::Note(p) = &self.page
            && let Ok(rest) = p.strip_prefix(&was)
        {
            self.page = Page::Note(to.join(rest));
        }
        self.journal.refresh();
        self.sync_next_frame();
    }

    pub fn move_note(&mut self, page: Page, folder: &Path) {
        self.over = None;
        let open = page == self.page;
        if open && !self.save() {
            return;
        }
        let Page::Note(from) = (if open { self.page.clone() } else { page }) else { return };
        if from.parent() == Some(folder) {
            return;
        }
        let to = journal::free(folder, &from.file_stem().unwrap_or_default().to_string_lossy(), None);
        if crate::vfs::exists(&from)
            && let Err(e) = crate::vfs::create_dir_all(folder).and_then(|()| crate::vfs::rename(&from, &to))
        {
            return self.say(format!("Couldn’t move “{}”: {e}.", self.called(&Page::Note(from))));
        }
        history::follow(&self.journal.folder, &from, &to);
        if let Some(note) = self.journal.notes.remove(&from) {
            self.journal.notes.insert(to.clone(), note);
        }
        self.repin(&from, &to);
        if open {
            self.page = Page::Note(to);
        }
        // So you can see where it went.
        self.set_closed(folder, false);
        self.sync_next_frame();
    }

    /// A folder goes to the Deleted folder with everything in it.
    fn delete_folder(&mut self, folder: &Path, tx: &mut Tx) {
        self.settle_on(None);
        if !self.save() {
            return;
        }
        let name = vault_name(folder);
        let deleted = self.journal.deleted_folder();
        let to = journal::free_folder(&deleted, &name);
        if let Err(e) = crate::vfs::create_dir_all(&deleted).and_then(|()| crate::vfs::rename(folder, &to)) {
            return self.say(format!("Couldn’t delete “{name}”: {e}."));
        }
        self.unpin(folder);
        history::follow(&self.journal.folder, folder, &to);
        self.journal.refresh();
        self.listed += 1;
        if matches!(&self.page, Page::Note(p) if p.starts_with(folder)) {
            self.go(Page::Day(journal::today()), tx);
        }
        self.toast = Some(Toast { text: format!("Moved “{name}” and its notes to Deleted folder."), act: Some(Act::Restore { from: to, to: folder.to_owned(), open: false }), until: None });
        self.sync_after_change(tx);
    }

    pub fn reveal(&mut self, path: &Path, tx: &mut Tx) {
        // There's no folder to show in a browser: the vault is on the server.
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (path, tx);
            return self.say("In the browser, your vault lives on your server, so there’s no folder to show.".into());
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let path = if crate::vfs::exists(path) { path } else { &self.journal.folder };
            if tx.reveal_path(path).is_err() {
                self.say(format!("Journal: {}", self.journal.folder.display()));
            }
        }
    }

    pub fn run(&mut self, c: Command, tx: &mut Tx) {
        match c {
            Command::Today => return self.go(Page::Day(journal::today()), tx),
            Command::Home => return self.go_home(tx),
            Command::New => {
                // Beside the one that's open.
                let folder = match &self.page {
                    Page::Note(p) => p.parent().map(Path::to_owned),
                    _ => None,
                };
                return self.new_note(&folder.unwrap_or(self.journal.notes_folder()), tx);
            }
            Command::NewFolder => return self.name_folder(None, None, tx),
            Command::Alone => {
                self.alone = !self.alone;
                self.whole = false;
                // The caret goes back to the paragraph it all came from.
                if let Some(me) = self.me.filter(|&me| self.tree.has(me)) {
                    let top = self.tree.chain(me)[0];
                    if self.alone && top != me {
                        self.settle_on(Some(top));
                        self.field(top).set_caret(usize::MAX);
                    }
                    tx.keep_on_screen(block_key(top));
                }
                let at = self.me.unwrap_or(self.tree.paragraphs()[0]);
                self.slide(at, tx);
            }
            Command::Delete => return self.delete_note(self.page.clone(), tx),
            Command::Pin => {
                let page = self.page.clone();
                if pinnable(&page) {
                    self.toggle_pin(&page);
                }
            }
            Command::ExportPdf => return self.export_page(Format::Pdf, tx),
            Command::ExportHtml => return self.export_page(Format::Html, tx),
            Command::Print => return self.print_page(),
            Command::History => return self.open_versions(tx),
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
                self.set_theme(Some(dark), tx);
            }
            Command::Keys => {
                self.keys = !self.keys;
                return;
            }
            Command::Settings => {
                self.settings = !self.settings;
                if self.settings {
                    self.check_server();
                }
                return;
            }
            Command::Check => {
                self.settings = true;
                return self.check_updates();
            }
            Command::Map => return self.open_map(map::Scope::Page, tx),
            Command::VaultMap => return self.open_map(map::Scope::Vault, tx),
            Command::Stats => {
                self.stats = Some(journal::today().year());
                return;
            }
            Command::Bigger => self.set_zoom(self.zoom + 0.1),
            Command::Smaller => self.set_zoom(self.zoom - 0.1),
            Command::Table => {
                let id = self.here();
                typing::insert_table(self.field(id));
                self.step(tx);
                return self.focus(id, None, tx);
            }
            Command::Footnote => return self.insert_footnote(tx),
            Command::Updates => {
                let on = !update::ON.fetch_xor(true, Ordering::Relaxed);
                let _ = self.prefs.set("updates", &on);
            }
            Command::SyncNow => self.sync_now(tx),
            Command::UpdateServer => {
                self.settings = true;
                self.update_server_now();
            }
            Command::Spelling => {
                let on = !self.spelling;
                self.set_spelling(on);
            }
            Command::MakeNote => self.make_note(tx),
            Command::Lock => {
                if !self.journal.is_encrypted() {
                    return self.say("Not encrypted.".into());
                }
                self.lock(None, tx);
                return;
            }
            Command::Encrypt => return self.open_encrypt(tx),
            Command::Decrypt => return self.open_decrypt(tx),
            Command::Restart => {
                self.settle_on(None);
                if let Some(program) = self.update.clone().filter(|_| self.save())
                    && let Err(e) = update::relaunch(&program, tx)
                {
                    self.say(format!("Couldn’t restart: {e}. Opens next launch."));
                }
                return;
            }
            Command::Reveal => {
                self.save();
                self.reveal(&self.path(), tx);
            }
            Command::Find => return self.open_find(false, tx),
            Command::Folder => {
                // No local folders to choose between in a browser.
                #[cfg(target_arch = "wasm32")]
                return self.say("In the browser, your vault lives on your server, so there’s no folder to choose.".into());
                #[cfg(not(target_arch = "wasm32"))]
                {
                    let mut options = rune::FileDialogOptions::new();
                    options.title = "Choose a folder for the vault".into();
                    options.directory = self.journal.folder.parent().filter(|f| f.is_dir()).map(Path::to_owned);
                    tx.open_folder(options, |s: &mut App, answer, tx| match answer {
                        Ok(Some(folder)) => s.open_vault(folder, tx),
                        Err(e) => s.say(format!("Couldn’t show the folder dialog: {e}.")),
                        _ => {}
                    });
                }
            }
        }
        if let Some(me) = self.me {
            tx.focus_when_shown(field_key(me), false);
        }
    }

    /// While it's being dragged there's nothing to keep yet.
    pub fn set_side(&mut self, w: f32, keep: bool) {
        self.side_w = w;
        if keep {
            let _ = self.prefs.set("side_width", &w);
        }
    }

    pub fn set_split(&mut self, rows: Option<usize>, keep: bool) {
        self.split = rows;
        if keep {
            let _ = self.prefs.set("split", &rows);
        }
    }

    /// Ctrl and the wheel, or two fingers on a trackpad. It goes in the same steps as the keys.
    pub fn pinched(&mut self, by: f32) {
        self.pinch += by;
        if self.pinch.abs() >= 0.1 {
            self.set_zoom(self.zoom + 0.1 * self.pinch.signum());
            self.pinch = 0.0;
        }
    }

    pub fn set_zoom(&mut self, zoom: f32) {
        self.zoom = (zoom.clamp(0.7, 3.0) * 10.0).round() / 10.0;
        let _ = self.prefs.set("zoom", &self.zoom);
    }

    pub fn sort_by_name(&mut self, on: bool) {
        self.by_name = on;
        self.listed += 1;
        let _ = self.prefs.set("sort_by_name", &on);
    }

    /// From the palette or the field's menu, and remembered.
    pub fn set_spelling(&mut self, on: bool) {
        self.spelling = on;
        let _ = self.prefs.set("spellcheck", &on);
    }

    /// A box clicked, which ticks or unticks it. It's a step of its own, so undo takes it back.
    pub fn tick(&mut self, id: Id, pill: &str, tx: &mut Tx) {
        if !self.tree.has(id) {
            return;
        }
        task::toggle(self.field(id), pill);
        self.step(tx);
    }
}

impl Command {
    pub fn label(self, s: &App) -> &'static str {
        match self {
            Command::Today => "Today",
            Command::Home => "Home",
            Command::Fold if s.fold => "Unfold thoughts",
            Command::Fold => "Fold thoughts",
            Command::New => "New note",
            Command::Delete if matches!(s.page, Page::Day(_)) => "Delete day",
            Command::Delete => "Delete note",
            Command::Sidebar if s.sidebar => "Hide sidebar",
            Command::Sidebar => "Show sidebar",
            Command::Dark if s.drawn_dark.get() => "Light mode",
            Command::Dark => "Dark mode",
            Command::Folder => "Switch vault…",
            Command::NewFolder => "New folder…",
            Command::Alone if s.alone => "Show thoughts",
            Command::Alone => "Hide thoughts",
            Command::Map => "Page map",
            Command::VaultMap => "Vault map",
            Command::Reveal => "Show file",
            Command::Find => "Find in page",
            Command::Keys => "Shortcuts",
            Command::Stats => "Statistics",
            Command::Bigger => "Bigger text",
            Command::Smaller => "Smaller text",
            Command::Spelling if s.spelling => "Turn off spell check",
            Command::Spelling => "Turn on spell check",
            Command::Updates if update::ON.load(Ordering::Relaxed) => "Turn off automatic updates",
            Command::Updates => "Turn on automatic updates",
            Command::Check => "Check for updates",
            Command::Settings => "Settings",
            Command::SyncNow => "Sync now",
            Command::UpdateServer => "Update server",
            Command::Restart => "Restart to update",
            Command::Pin if s.is_pinned(&s.page) => "Unpin this page",
            Command::Pin => "Pin this page",
            Command::ExportPdf => "Export PDF…",
            Command::ExportHtml => "Export HTML…",
            Command::Print => "Print…",
            Command::History => "Page history",
            Command::MakeNote => "Thought to note",
            Command::Lock => "Lock vault",
            Command::Encrypt => "Encrypt vault…",
            Command::Decrypt => "Decrypt vault…",
            Command::Table => "Add table",
            Command::Footnote => "Add footnote",
        }
    }

    /// Other words someone might look for it by.
    fn also(self) -> &'static [&'static str] {
        match self {
            Command::New => &["create", "add"],
            Command::Delete => &["remove", "trash", "delete this note", "delete this day"],
            Command::Fold => &["collapse", "expand", "unfold", "show every thought in full", "fold long thoughts"],
            Command::Dark => &["theme", "appearance", "night mode", "light and dark", "switch between light and dark"],
            Command::Folder => &["switch", "change location", "directory", "workspace", "open or create a vault"],
            Command::NewFolder => &["create", "organize", "group", "new folder for notes"],
            Command::Alone => &["main thread", "children", "focus"],
            Command::Map => &["picture", "graph", "where thoughts lead", "links", "map of this page", "map of this"],
            Command::VaultMap => &["graph", "links", "pages", "wikilinks", "picture", "map of the vault"],
            Command::Reveal => &["reveal", "open in Finder", "Explorer", "show this page’s file"],
            Command::Find => &["search this page", "replace", "find in this page"],
            Command::Keys => &["help", "hotkeys", "keyboard shortcuts"],
            Command::Stats => &["streaks", "words", "heatmap", "count", "numbers"],
            Command::Bigger | Command::Smaller => &["zoom", "size", "font size", "scale", "make everything"],
            Command::Updates => &["upgrade", "version", "automatic updates"],
            Command::Check => &["upgrade", "version", "new version", "update now"],
            Command::Settings => &["preferences", "options", "config", "theme", "text size"],
            Command::SyncNow => &["sync", "server", "upload", "download", "whorl-server"],
            Command::UpdateServer => &["server", "upgrade server", "whorl-server", "new server version"],
            Command::Spelling => &["spelling", "typos", "misspelt", "dictionary"],
            Command::Pin => &["unpin", "bookmark", "top", "favourite"],
            Command::ExportPdf => &["save", "pdf file", "share", "export as pdf"],
            Command::ExportHtml => &["web", "save", "html file", "share", "export as html"],
            Command::Print => &["printer", "pdf", "paper"],
            Command::History => &["versions", "restore", "earlier versions", "undo", "show this page’s history"],
            Command::MakeNote => &["note", "page", "split out", "extract", "link", "turn this thought into a note"],
            Command::Lock => &["passphrase", "password", "secure", "privacy", "lock the vault"],
            Command::Encrypt => &["passphrase", "password", "secure", "cipher", "encrypt the vault"],
            Command::Decrypt => &["remove encryption", "plain text", "unencrypt", "turn off encryption"],
            Command::Table => &["grid", "columns", "rows", "insert a table"],
            Command::Footnote => &["note", "reference", "citation", "endnote", "insert a footnote"],
            Command::Today => &["go to today"],
            Command::Home => &["start", "welcome", "nothing open", "dashboard", "home screen"],
            Command::Sidebar => &["hide the sidebar", "show the sidebar"],
            Command::Restart => &[],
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

/// As far down the page as the block is. Bringing this into view never moves the page sideways,
/// which would be a jump.
pub fn here_key(id: Id) -> String {
    format!("here-{id}")
}

/// The lists in the sidebar.
pub const LISTS: [&str; 2] = ["notes", "days"];
/// How long a list has to be still before it lines up with its rows.
const STILL: f64 = 0.15;

/// The name of a folder while it's being typed.
pub const NAMING: &str = "naming-field";
/// The passphrase on the lock screen, and the two typed for a new one.
pub const UNLOCK: &str = "unlock-field";
pub const PASS: &str = "pass-field";
pub const AGAIN: &str = "again-field";

/// The title of a note.
pub const TITLE: &str = "title-field";

/// The sync settings fields.
pub const SYNC_SERVER: &str = "sync-server-field";
pub const SYNC_TOKEN: &str = "sync-token-field";
pub const SYNC_VAULT: &str = "sync-vault-field";

/// What the find bar is looking for, and what it replaces it with.
pub const FIND: &str = "find-query";
pub const REPLACE: &str = "find-with";

pub fn field_key(id: Id) -> String {
    format!("field-{id}")
}

// ---- hooks ----

/// Gives the maths client the window's waker, so that a finished render wakes the page.
pub fn setup(s: &mut App, wake: rune::Waker) {
    s.pictures = rune::ImageCache::new(wake.clone());
    s.math.set_waker(wake);
}

pub fn poll(s: &mut App, now: f64, tx: &mut Tx) -> bool {
    // Starts queued renders and says whether any finished, so the page draws them.
    let mut changed = s.math.changed();
    // A token typed in the settings is kept as it's typed.
    s.remember_token();
    // A long page draws only the blocks near the viewport, and scrolling doesn't rebuild the
    // view by itself: once the scroll carries past the margin that was built, build again so
    // what's scrolled to gets drawn.
    if s.tree.len() > 200 {
        let (y, x) = s.built_at.get();
        if (s.scroll.get() - y).abs() > 600.0 || (s.seen.get().1 - x).abs() > 600.0 {
            changed = true;
        }
    }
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
    if s.line_up.is_some_and(|t| t <= now) {
        s.line_up = None;
        for (key, at) in LISTS.iter().zip(&s.lists) {
            let to = (at.get() / crate::view::ROW_H).round() * crate::view::ROW_H;
            if (to - at.get()).abs() > 0.5 {
                tx.scroll_to_with(*key, 0.0, to, theme::FADE.enter);
            }
        }
    }
    if s.journal.is_encrypted() && !s.journal.is_locked() && s.lock_when_idle(now, tx) {
        changed = true;
    }
    if s.slid_at.is_some_and(|t| t <= now) {
        s.slid_at = None;
        changed = true;
    }
    if s.save_at.is_some_and(|t| t <= now) {
        let quiet = s.toast.is_none();
        let was_dirty = s.dirty;
        s.save();
        changed = true;
        if was_dirty && !s.dirty {
            // A few seconds after a save, so a burst of saving is one sync.
            s.schedule_sync(tx, now + SYNC_AFTER_SAVE);
        }
        if quiet && s.toast.is_some() {
            tx.animated();
        }
    }
    if s.sync_at.is_some_and(|t| t <= now) {
        s.sync_at = Some(now + SYNC_EVERY);
        tx.wake_at(now + SYNC_EVERY);
        s.start_sync(tx);
    }
    if s.check_at.is_some_and(|t| t <= now) {
        s.check_at = Some(now + CHECK);
        tx.wake_at(now + CHECK);
        changed |= s.outside(tx);
    }
    changed
}

/// Coming back to the window. Anything changed outside while it was away is looked for at once.
pub fn window_focus(s: &mut App, on: bool, tx: &mut Tx) {
    if !on {
        s.save();
        return;
    }
    s.outside(tx);
    s.sync_soon(tx);
}

pub fn close_request(s: &mut App, _: &mut Tx) -> CloseResponse {
    // A page that can't be saved says why, and keeps the window open.
    if s.save() { CloseResponse::Close } else { CloseResponse::Defer }
}

/// Shortcuts that work anywhere in the window.
pub fn shortcut(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let m = ev.mods;
    // The lock screen has only its passphrase field, which takes what's typed.
    if s.journal.is_locked() {
        return false;
    }
    s.touched = tx.clock();
    if let Some(dialog) = &s.vault {
        return match ev.key {
            Key::Escape => {
                s.vault = None;
                true
            }
            Key::Enter if matches!(dialog, VaultDialog::Decrypt) => {
                s.decrypt_now(tx);
                true
            }
            _ => false,
        };
    }
    if s.menu.is_some() {
        return menu_key(s, ev, tx);
    }
    // Ctrl+F and Ctrl+H find and replace from anywhere, the palette included.
    match ev.key {
        Key::Command('f') if !m.alt && !m.shift && !s.home => {
            s.open_find(false, tx);
            return true;
        }
        Key::Command('h') if !m.alt && !m.shift && !s.home => {
            s.open_find(true, tx);
            return true;
        }
        _ => {}
    }
    // Escape lets go of the `[[` picker, leaving the brackets as they were typed.
    if s.link.is_some() && ev.key == Key::Escape {
        s.link = None;
        return true;
    }
    if s.palette.is_some() {
        return palette_key(s, ev, tx);
    }
    if s.versions.is_some() {
        return versions_key(s, ev, tx);
    }
    // The map is a picture of the writing as it was, so the keys that change it wait.
    if s.map.is_some() && matches!(ev.key, Key::Command('z' | 'y' | 'b' | 'i' | 'u' | 'x')) {
        return true;
    }
    if s.find.is_some() && find_key(s, ev, tx) {
        return true;
    }
    // On home there's no writing to type into, undo or mark up: only getting somewhere. Naming a
    // folder in the sidebar still works as it does on a page.
    if s.home && s.naming.is_none() {
        return match &ev.key {
            Key::Command(c) if !m.alt => match (c, m.shift) {
                ('k' | 'p', false) => {
                    s.open_palette(tx);
                    true
                }
                ('t', false) => {
                    s.run(Command::Today, tx);
                    true
                }
                ('n', false) => {
                    s.run(Command::New, tx);
                    true
                }
                ('\\', false) => {
                    s.run(Command::Sidebar, tx);
                    true
                }
                ('/' | '?', _) => {
                    s.run(Command::Keys, tx);
                    true
                }
                (',', false) => {
                    s.run(Command::Settings, tx);
                    true
                }
                ('l', false) => {
                    s.run(Command::Lock, tx);
                    true
                }
                ('=' | '+', _) => {
                    s.set_zoom(s.zoom + 0.1);
                    true
                }
                ('-' | '_', _) => {
                    s.set_zoom(s.zoom - 0.1);
                    true
                }
                ('0', false) => {
                    s.set_zoom(1.0);
                    true
                }
                _ => false,
            },
            _ => false,
        };
    }
    match &ev.key {
        Key::Command(c) if !m.alt => {
            match (c, m.shift) {
                ('z', false) => s.undo(false, tx),
                ('z', true) | ('y', false) => s.undo(true, tx),
                ('k' | 'p', false) => s.open_palette(tx),
                ('l', false) => s.run(Command::Lock, tx),
                ('s', false) => {
                    s.save();
                }
                ('t', false) => s.run(Command::Today, tx),
                ('n', false) => s.run(Command::New, tx),
                ('.', false) => s.run(Command::Fold, tx),
                ('e', false) => s.run(Command::Alone, tx),
                ('\\', false) => s.run(Command::Sidebar, tx),
                ('/' | '?', _) => s.run(Command::Keys, tx),
                (',', false) => s.run(Command::Settings, tx),
                ('[', false) => s.turn(false, tx),
                (']', false) => s.turn(true, tx),
                ('=' | '+', _) => s.set_zoom(s.zoom + 0.1),
                ('-' | '_', _) => s.set_zoom(s.zoom - 0.1),
                ('0', false) => s.set_zoom(1.0),
                ('b', false) => s.mark(Mark::Bold, tx),
                ('i', false) => s.mark(Mark::Italic, tx),
                ('u', false) => s.mark(Mark::Underline, tx),
                ('x', true) => s.mark(Mark::Strike, tx),
                ('h', true) => s.mark(format::highlight(), tx),
                _ => return false,
            }
            true
        }
        Key::Escape | Key::Enter if s.naming.as_ref().is_some_and(|n| !n.name.is_composing()) => {
            s.named_folder(ev.key == Key::Enter);
            tx.blur();
            true
        }
        Key::Escape if s.settings => {
            s.settings = false;
            true
        }
        Key::Escape if s.keys => {
            s.keys = false;
            true
        }
        Key::Escape if s.stats.is_some() => {
            s.stats = None;
            true
        }
        Key::Escape if s.toast.is_some() => {
            s.toast = None;
            true
        }
        Key::Escape if s.map.is_some() => {
            s.close_map(tx);
            true
        }
        Key::Escape => {
            s.let_go(tx);
            true
        }
        // With the caret nowhere, or in a note's title, the writing is the place to start.
        Key::Up | Key::Down | Key::Left | Key::Right if m.alt && !m.cmd && !m.shift && !s.keys && s.me.is_none() && s.map.is_none() => {
            s.hop(&ev.key, tx);
            true
        }
        _ if m.cmd || m.alt || m.ctrl || m.logo || s.keys || s.settings || s.map.is_some() || s.stats.is_some() || tx.focused().is_some() => false,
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

/// Nothing gets past an open menu.
fn menu_key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(m) = &mut s.menu else { return false };
    let n = m.items.len();
    match &ev.key {
        Key::Down => m.at = Some(m.at.map_or(0, |at| (at + 1) % n)),
        Key::Up => m.at = Some(m.at.map_or(n - 1, |at| (at + n - 1) % n)),
        Key::Home => m.at = Some(0),
        Key::End => m.at = Some(n - 1),
        Key::Enter => {
            if let Some(item) = m.at.map(|at| m.items[at].clone()) {
                s.pick_item(item, tx);
            }
        }
        Key::Text(t) if t == " " => {
            if let Some(item) = m.at.map(|at| m.items[at].clone()) {
                s.pick_item(item, tx);
            }
        }
        Key::Escape | Key::Tab => s.close_menu(tx),
        _ => {}
    }
    true
}

/// Keys while the find bar is open. Escape closes it from anywhere. Enter and the arrows step
/// through the matches from its fields, and Enter in the replace field replaces the current one.
fn find_key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let focus = tx.focused();
    let in_bar = matches!(focus, Some(FIND | REPLACE));
    let replacing = focus == Some(REPLACE);
    match &ev.key {
        Key::Escape => s.close_find(tx),
        Key::Enter if in_bar && replacing && !ev.mods.shift => s.replace_here(tx),
        Key::Enter if in_bar => s.step_find(!ev.mods.shift, tx),
        Key::Up | Key::Down if in_bar && !ev.mods.cmd && !ev.mods.alt => s.step_find(ev.key == Key::Down, tx),
        _ => return false,
    }
    true
}

/// While the versions are open, the keys pick one, bring it back or let go of it.
fn versions_key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(v) = &s.versions else { return false };
    let (at, last) = (v.at, v.list.len().saturating_sub(1));
    match &ev.key {
        Key::Escape => s.close_versions(tx),
        Key::Up => {
            let to = at.saturating_sub(1);
            s.select_version(to);
            tx.scroll_into_view(format!("version-{to}"));
        }
        Key::Down => {
            let to = (at + 1).min(last);
            s.select_version(to);
            tx.scroll_into_view(format!("version-{to}"));
        }
        Key::Enter => s.bring_back(tx),
        // Nothing else reaches the page while it's open.
        _ => {}
    }
    true
}

fn palette_key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(p) = &mut s.palette else { return false };
    let last = p.offers.len().saturating_sub(1);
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
            if let Some(go) = p.offers.get(p.at.min(last)).map(|o| o.go.clone()) {
                s.choose(go, tx);
            }
        }
        Key::Tab => {}
        Key::Command('k' | 'p') => s.close_palette(tx),
        _ => return false,
    }
    true
}
