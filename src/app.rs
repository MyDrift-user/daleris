use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, pos2, vec2, Align2, Color32, CornerRadius, FontId, Key, Rect, Response, Sense, Stroke, StrokeKind, TextureHandle, Ui};

use daleris_integration::target;

use crate::dirsize::DirSize;
use crate::bg;
use crate::fsx::{self, Cloud, CloudRoot, Drive, DriveKind, Entry, FailKind, FolderError, Place};
use crate::listing::{self, folder_key, DateRange, ListFilter, SizeRange, SortKey, SortRow, SortSpec};
use crate::i18n::{tr, tr_dyn, tx};
use crate::live;
use crate::policy;
use crate::search::{self, Index, Query, Search};
use crate::shell::{self, ImgReq, Loader, Op};
use crate::theme::*;
use crate::util::*;

mod actions;
mod activity;
mod archives;
mod arrange;
mod chrome;
mod compress;
mod editors;
mod file_icons;
mod fused;
mod git_page;
mod git_sync;
mod git_ui;
mod intro;
mod glass;
mod phosphor_icons;
mod integration_page;
mod downloads_page;
mod check_page;
mod download_window;
mod duplicates_page;
mod history_page;
mod list;
mod menu;
mod menu_layout;
mod menu_memory;
mod miniatures;
mod picker;
mod openers;
mod own_icons;
mod media_view;
mod panes;
mod pdf_view;
mod ops;
mod props;
mod quick_look;
mod recents;
mod rename_many;
mod saved_searches;
mod servers;
mod settings_page;
mod shapes;
mod shelf;
mod shortcuts;
mod sidebar;
mod transfers;

use actions::*;
use chrome::{action_button, page_column, primary_button, secondary_button};
use picker::field_dropdown;
pub use git_sync::{add_git_server, git_for_browser};
pub use integration_page::{handle_integration_command, set_browser_downloads, Wanted};
pub use transfers::serve as serve_transfers;
pub use download_window::{serve as serve_download_window, start as show_download};
pub use picker::{end_with_parent as end_pick_with_parent, read_request as read_pick_request, Picker};
use file_icons::{Art, IconFor};

// ====================================================================== model

#[derive(Clone, PartialEq, Debug)]
pub enum Loc {
    ThisPc,
    Settings,
    Downloads,
    Duplicates,
    Dir(PathBuf),
}

impl Loc {
    /// One of Daleris's own pages: there's only ever one tab of each, in the window it was opened in.
    fn is_page(&self) -> bool {
        matches!(self, Loc::Settings | Loc::Downloads | Loc::Duplicates)
    }
    fn path(&self) -> Option<&Path> {
        match self {
            Loc::Dir(p) => Some(p),
            _ => None,
        }
    }
    fn title(&self) -> String {
        match self {
            Loc::ThisPc => tr("This PC").into(),
            Loc::Settings => tr("Settings").into(),
            Loc::Downloads => tr("Downloads").into(),
            Loc::Duplicates => tr("Duplicates").into(),
            Loc::Dir(p) if fsx::is_shell(p) => crate::shellpath::title(p, tr("Portable device")),
            Loc::Dir(p) if fsx::is_remote(p) => crate::remote::place_name(p).unwrap_or_else(|| crate::remote::title(p)),
            Loc::Dir(p) => match p.file_name() {
                Some(n) => known_place_name(p).unwrap_or_else(|| n.to_string_lossy().to_string()),
                None => p.to_string_lossy().trim_end_matches('\\').to_string(),
            },
        }
    }
}

/// The known folders, as (the name Daleris gives one, where it is), for naming them as Explorer does.
static KNOWN_PLACES: std::sync::OnceLock<Vec<(String, PathBuf)>> = std::sync::OnceLock::new();

/// A known folder's name in the language shown, "Dokumente" for Documents, when `p` is one. Home keeps its own name,
/// the person's, as in Explorer.
fn known_place_name(p: &Path) -> Option<String> {
    let known = KNOWN_PLACES.get_or_init(|| fsx::known_folders().into_iter().map(|k| (k.name, k.path)).collect());
    known.iter().find(|(name, path)| name != "Home" && fsx::same_path(path, p)).map(|(name, _)| tr_dyn(name)) // i18n-ignore: place name compared as a key
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Details,
    Icons,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Subfolders,
    ThisFolder,
    AllDrives,
}

struct Rename {
    key: String,
    path: PathBuf,
    buf: String,
    focus: bool,
}

/// An item seen changing size: since when, its size then and now, and when it last changed.
#[derive(Clone, Copy, Debug)]
struct Growth {
    first: Instant,
    first_size: u64,
    last: Instant,
    size: u64,
}

/// A tab that was closed: where it was in the strip, and what it showed.
struct ClosedTab {
    at: usize,
    loc: Loc,
    back: Vec<Loc>,
    fwd: Vec<Loc>,
}

struct Tab {
    id: u64,
    loc: Loc,
    /// what other people's Daleris says it's doing here, by item name in lower case
    marks: HashMap<String, crate::marks::Mark>,
    /// items whose size changed, or that appeared, while this folder was shown: someone is writing them
    growing: HashMap<String, Growth>,
    /// who has what open, by item name in lower case: this PC and lock files, and other people's notes
    open_here: HashMap<String, Vec<crate::presence::Opener>>,
    open_notes: HashMap<String, Vec<crate::marks::Mark>>,
    /// when this folder was last looked at for that
    presence_known: bool,
    back: Vec<Loc>,
    fwd: Vec<Loc>,
    entries: Vec<Entry>,
    incoming: Vec<Entry>,
    view: Vec<u32>,
    dirty: bool,
    loading: bool,
    refreshing: bool,
    generation: u64,
    cancel: Arc<AtomicBool>,
    load_start: Instant,
    /// since when it shows this folder
    opened: Instant,
    /// how long this folder took the last time it was read
    load_time: Option<Duration>,
    error: Option<FolderError>,
    /// trying again without being asked: what's on screen stays until there's an answer
    quiet: bool,
    /// when to try again by itself, and how long to wait the time after
    retry_at: Option<Instant>,
    retry_wait: Duration,
    /// Network folders get looked at now and then, as nothing else says when a server goes away.
    probe_at: Instant,
    probe_since: Option<Instant>,
    /// that look is taking its time
    stalled: bool,
    /// a reconnect with a possible password prompt is under way
    reconnecting: bool,
    sel: HashSet<String>,
    sel_info: (usize, u64),
    cursor: Option<usize>,
    anchor: Option<usize>,
    /// the keys of the items the two were on, from when `entries` was replaced until `view` is for the new ones
    held: Option<[Option<String>; 2]>,
    scroll_to: Option<usize>,
    /// how many items are beside each other, and how many lines of the list fit on the screen
    cols: usize,
    lines: usize,
    /// the large icons on the screen last, whose previews were asked for
    drawn: std::ops::Range<usize>,
    sort: SortKey,
    asc: bool,
    dirs_first: bool,
    /// all entries in sorted order, of which `view` is what passes the filters
    order: Vec<u32>,
    /// what `order` was made for
    order_for: Option<(SortSpec, usize, u64)>,
    /// goes up each time `entries` is replaced
    stamp: u64,
    /// a big folder is being sorted away from the window
    sorting: bool,
    sort_token: u64,
    last_rebuild: Instant,
    /// the filter panel's choices
    filter: ListFilter,
    filter_open: bool,
    /// a custom extension being typed in the filter panel
    filter_ext: String,
    /// how many items the view would show without the filter panel
    shown_of: usize,
    /// where the filter button is, for the panel to open under it
    filter_anchor: Option<Rect>,
    /// (extension, how many) of what's in the folder, for the filter panel to offer
    type_stats_all: Vec<(String, usize)>,
    rename: Option<Rename>,
    /// Windows is making a new item: what there was before, its file ending, and since when
    awaits_new: Option<(HashSet<String>, String, Instant)>,
    query: String,
    scope: Scope,
    /// the saved search it shows
    saved: Option<saved_searches::Opened>,
    /// searching only this network folder, as subfolders on network drives aren't searched
    net_shallow: bool,
    /// the network folder whose subfolders were searched anyway, this once
    net_deep_for: Option<PathBuf>,
    search: Option<Search>,
    watcher: Option<fsx::Watcher>,
    watched: Option<PathBuf>,
    refresh_at: Option<Instant>,
    select_after_load: Option<String>,
    in_cloud: bool,
    typeahead: (String, Instant),
    /// why the search text can't be used (an invalid regex)
    query_error: Option<String>,
    /// how many entries of each type (extension, is folder) the view shows: sizes the Type column
    type_stats: Vec<(String, bool, usize)>,
    /// a selection rectangle being dragged out over the list
    band: Option<Band>,
    /// a click on the name of the item that was already the only one selected: renames it, as in Explorer, unless a
    /// second click makes it a double-click first. The item's key, and when.
    rename_click: Option<(String, Instant)>,
}

/// The rectangle dragged out from empty space to select what it touches. Points are in the list's own coordinates,
/// which scroll with it, so it keeps hold of rows scrolled out of sight.
struct Band {
    from: egui::Pos2,
    to: egui::Pos2,
    /// what was selected before, kept with Ctrl held
    kept: HashSet<String>,
    /// `from` is still a point on the screen: it was started where the list's scrolling wasn't known
    on_screen: bool,
}

impl Tab {
    fn new(id: u64, loc: Loc) -> Tab {
        Tab {
            id,
            loc,
            back: Vec::new(),
            fwd: Vec::new(),
            entries: Vec::new(),
            incoming: Vec::new(),
            view: Vec::new(),
            dirty: false,
            loading: false,
            refreshing: false,
            generation: 0,
            cancel: Arc::new(AtomicBool::new(false)),
            load_start: Instant::now(),
            opened: Instant::now(),
            load_time: None,
            error: None,
            quiet: false,
            retry_at: None,
            retry_wait: FIRST_RETRY,
            probe_at: Instant::now(),
            probe_since: None,
            stalled: false,
            reconnecting: false,
            sel: HashSet::new(),
            sel_info: (0, 0),
            cursor: None,
            anchor: None,
            held: None,
            scroll_to: None,
            cols: 1,
            lines: 18,
            drawn: 0..0,
            sort: SortKey::Name,
            asc: true,
            dirs_first: true,
            order: Vec::new(),
            order_for: None,
            stamp: 0,
            sorting: false,
            sort_token: 0,
            last_rebuild: Instant::now(),
            filter: ListFilter::default(),
            filter_open: false,
            filter_ext: String::new(),
            shown_of: 0,
            filter_anchor: None,
            type_stats_all: Vec::new(),
            rename: None,
            awaits_new: None,
            query: String::new(),
            scope: Scope::Subfolders,
            saved: None,
            net_shallow: false,
            net_deep_for: None,
            search: None,
            watcher: None,
            watched: None,
            refresh_at: None,
            marks: HashMap::new(),
            growing: HashMap::new(),
            open_here: HashMap::new(),
            open_notes: HashMap::new(),
            presence_known: false,
            select_after_load: None,
            in_cloud: false,
            typeahead: (String::new(), Instant::now()),
            query_error: None,
            type_stats: Vec::new(),
            band: None,
            rename_click: None,
        }
    }
    fn searching(&self) -> bool {
        self.search.is_some()
    }
    fn dir(&self) -> Option<&Path> {
        self.loc.path()
    }
    /// Items here have other names now. In the list right away, and so not taken for new files somebody is writing.
    fn renamed(&mut self, steps: &[(PathBuf, PathBuf)]) {
        let Some(dir) = self.dir().map(Path::to_path_buf) else { return };
        let mut at: HashMap<String, usize> = self.entries.iter().enumerate().map(|(i, e)| (e.key().into_owned(), i)).collect();
        for (from, to) in steps.iter().filter(|(from, _)| from.parent().is_some_and(|p| fsx::same_path(p, &dir))) {
            let (Some(old), Some(new)) = (from.file_name(), to.file_name()) else { continue };
            let Some(i) = at.remove(key_of(old).as_ref()) else { continue };
            let e = &mut self.entries[i];
            e.name = new.to_string_lossy().into();
            e.lower = fsx::lower_of(&e.name);
            e.raw = new.to_str().is_none().then(|| new.into());
            at.insert(e.key().into_owned(), i);
        }
        self.order_for = None;
        self.dirty = true;
    }

    /// The folder was changed at `now`: it's read again soon. What changes until then is one with it, and a folder that
    /// takes long to read isn't read without a pause.
    fn changed(&mut self, now: Instant) {
        let pace = self.load_time.map_or(Duration::ZERO, |t| (t * 6).clamp(Duration::from_millis(300), Duration::from_secs(5)));
        self.refresh_at.get_or_insert((now + Duration::from_millis(120)).max(self.load_start + pace));
    }

    /// Is it being read for the first time, or again for longer than a moment? A folder something is written in is read
    /// several times a second, and nothing should blink for that.
    fn waits(&self) -> bool {
        self.loading && (!self.refreshing || self.load_start.elapsed() > Duration::from_millis(500))
    }

    /// What's selected, of what the list shows.
    fn selected(&self) -> impl Iterator<Item = &Entry> {
        self.view.iter().map(|&i| &self.entries[i as usize]).filter(|e| self.sel.contains(&*e.key()))
    }

    /// The keys of the items the cursor and the anchor are on.
    fn on(&self) -> [Option<String>; 2] {
        [self.cursor, self.anchor].map(|at| Some(self.entries.get(*self.view.get(at?)? as usize)?.key().into_owned()))
    }

    /// Puts the cursor and the anchor back on the items they were on, in a list that was made anew. Where one has gone,
    /// they stay at its place.
    fn stay_on(&mut self, on: [Option<String>; 2]) {
        let last = self.view.len().checked_sub(1);
        let find = |key: &String| self.view.iter().position(|&i| self.entries[i as usize].key() == *key);
        let [cursor, anchor] = on.map(|key| key.as_ref().and_then(find));
        self.cursor = cursor.or(self.cursor.min(last));
        self.anchor = anchor.or(self.anchor.min(last));
    }

    fn spec(&self) -> SortSpec {
        SortSpec { key: self.sort, asc: self.asc, dirs_first: self.dirs_first }
    }
    fn set_spec(&mut self, s: SortSpec) {
        self.sort = s.key;
        self.asc = s.asc;
        self.dirs_first = s.dirs_first;
    }
    /// Is the filter panel hiding things that would show otherwise?
    fn filtered(&self) -> bool {
        self.filter.is_active() && !self.searching()
    }
}

/// How long until a folder that failed is tried again by itself, doubling up to `LAST_RETRY`.
const FIRST_RETRY: Duration = Duration::from_secs(5);
const LAST_RETRY: Duration = Duration::from_secs(30);
/// How often an open network folder is looked at, and when a look that hasn't come back counts as trouble.
const PROBE_EVERY: Duration = Duration::from_secs(8);
const PROBE_SLOW: Duration = Duration::from_secs(4);
/// A network drive that hasn't said how it is by now looks unavailable until it does.
const DRIVE_SLOW: Duration = Duration::from_secs(4);
/// How often drives are looked at when nothing else asks for it.
const DRIVE_POLL: Duration = Duration::from_secs(15);

/// The system's theme or accent isn't what it was, see `watch_colours`.
static COLOURS_CHANGED: AtomicBool = AtomicBool::new(false);

/// Looks for a change of the system's theme and accent without drawing for it.
fn watch_colours(ctx: egui::Context) {
    bg::spawn("colours", move || {
        // on Linux, asking about motion starts three programs, so that's done once a minute
        let every = if cfg!(target_os = "linux") { 30 } else { 1 };
        let mut was = (system_dark(), system_accent(), crate::motion::system_still());
        let mut round = 0;
        crate::motion::set_system_still(was.2);
        loop {
            std::thread::sleep(Duration::from_secs(2));
            round += 1;
            let is = (system_dark(), system_accent(), if round % every == 0 { crate::motion::system_still() } else { was.2 });
            if is != was {
                was = is;
                crate::motion::set_system_still(is.2);
                COLOURS_CHANGED.store(true, Ordering::Relaxed);
                ctx.request_repaint();
            }
        }
    });
}

/// Folders with more entries than this are sorted away from the window.
const BIG_FOLDER: usize = 30_000;
/// The list's width at which there's room for the preview pane beside it.
const LIST_LEAST: f32 = 360.0;
/// How narrow the preview pane can be made.
const PREVIEW_LEAST: f32 = 232.0;

/// A hundred thousand names take a moment to let go of, so that's done away from the window. The C library on Linux
/// keeps the memory for later unless it's told to give it back.
fn let_go(old: Vec<Entry>) {
    if old.len() > 5_000 {
        bg::spawn("let-go", move || {
            drop(old);
            #[cfg(all(target_os = "linux", target_env = "gnu"))]
            unsafe {
                libc::malloc_trim(0);
            }
        });
    }
}

/// How many entries there are of each type, the commonest first. The rest of a folder where nearly every file has an
/// ending of its own, as mail has, doesn't change how wide the Type column is by much.
fn commonest(counts: HashMap<(&str, bool), usize>) -> Vec<(String, bool, usize)> {
    let mut all: Vec<_> = counts.into_iter().collect();
    all.sort_unstable_by_key(|&(kind, n)| (std::cmp::Reverse(n), kind));
    all.into_iter().take(200).map(|((ext, d), n)| (ext.to_string(), d, n)).collect()
}

/// The item `lines` below the item `c`, or above it, of `n` with `cols` beside each other: the last one where the last line
/// ends before that, and in its own column of the first or last line where there aren't that many.
fn lines_away(c: usize, lines: isize, n: usize, cols: usize) -> usize {
    let (last, column) = (n.saturating_sub(1), c % cols);
    let to = c.saturating_add_signed(lines * cols as isize).max(column);
    to.min(last / cols * cols + column).min(last)
}

/// How many of the previews, by their size and the oldest first, are let go of: more than 800, or than fit in 150 MB.
/// `shown` stay whatever their size, as what's on the screen would only be made again.
fn too_many_thumbs(sizes: &[usize], shown: usize) -> usize {
    let (mut gone, mut bytes) = (0, sizes.iter().sum::<usize>());
    while sizes.len() - gone > shown && (sizes.len() - gone > 800 || bytes > 150 << 20) {
        bytes -= sizes[gone];
        gone += 1;
    }
    gone
}

enum Msg {
    /// a big folder's sort is done
    Sorted { tab: u64, token: u64, order: Vec<u32>, made_for: (SortSpec, usize, u64) },
    /// what a look at an open network folder found
    Probe { tab: u64, generation: u64, result: Result<(), FolderError> },
    Reconnected { tab: u64, result: Result<(), FolderError> },
    /// a drive came back while something was using it
    DrivesChanged,
    /// Of what was asked for: what went to the Recycle Bin or Trash, and what can't go there. Duplicates that changed
    /// meanwhile were left alone.
    /// `busy`: its number in the activity center
    Recycled { busy: u64, asked: Vec<PathBuf>, left: Vec<PathBuf>, gone: Vec<PathBuf>, no_bin: ops::Erase, result: Result<(), String> },
    /// a drive someone asked to eject
    Ejected { drive: Drive, result: Result<(), crate::eject::Refused> },
    /// the contents of a file, read away from the window
    FileText(Result<String, String>),
    Batch { tab: u64, generation: u64, batch: Vec<Entry> },
    /// what the window does with something that was done elsewhere, see `App::away`
    Then(Box<dyn FnOnce(&mut App) + Send>),
    /// the folder is read. Its order comes along, if it could be sorted there and then
    Done { tab: u64, generation: u64, err: Option<FolderError>, sorted: Option<(SortSpec, Vec<u32>)> },
    /// the notes in a tab's folder, read
    Marks { tab: u64, notes: crate::marks::Notes },
    /// who has what open in a tab's folder, from this PC and lock files
    Presence { tab: u64, open: HashMap<String, Vec<crate::presence::Opener>> },
    Changed { tab: u64 },
    Drives(Vec<Drive>),
    DriveDetail(Drive),
    Clouds(Vec<CloudRoot>),
    OpDone(Result<(), String>),
    /// from the process that copies; None when it's gone
    Transfer(Option<transfers::TransferNews>),
    /// a server was mounted (Linux/macOS): where it appeared
    #[allow(dead_code)]
    Connected(Result<PathBuf, String>),
    PropSize { generation: u64, bytes: u64, files: usize, dirs: usize, done: bool },
    Preview { generation: u64, content: PvContent, copy: Option<PathBuf> },
}

#[derive(Clone)]
enum PvContent {
    Loading,
    Text { text: String, truncated: bool, lines: usize },
    Binary,
    Folder { files: usize, dirs: usize, size: u64 },
    CloudOnly,
    Nothing,
}

struct Preview {
    path: Option<PathBuf>,
    entry: Option<Entry>,
    /// the tab's `stamp` when the entry was last looked at
    stamp: u64,
    /// the content is on its way
    reading: bool,
    generation: u64,
    content: PvContent,
    /// a file in an archive, as a copy that can be read
    copy: Option<PathBuf>,
    /// how large the picture shown last is itself, for its place until the next one is there
    picture: Option<egui::Vec2>,
    /// how high what stands below the picture or the text was in the last frame
    below: f32,
}

#[derive(Clone)]
struct Row {
    key: String,
    name: String,
    ext: String,
    is_dir: bool,
    size: u64,
    mtime: u64,
    ctime: u64,
    attrs: u32,
    path: PathBuf,
    folder: Option<String>,
}

/// Files being dragged, whether they're from the shelf, and those of them that are folders, which can be pinned.
#[derive(Clone)]
struct DragFiles(Vec<PathBuf>, bool, Vec<PathBuf>);

/// What a drop does, from the keys held when it's let go, as in Explorer.
#[derive(Clone, Copy, PartialEq, Debug)]
enum DropMode {
    /// Move on the same drive, copy to another one.
    Auto,
    /// Ctrl
    Copy,
    /// Shift
    Move,
}

impl DropMode {
    fn of(m: egui::Modifiers) -> DropMode {
        if m.ctrl {
            DropMode::Copy
        } else if m.shift {
            DropMode::Move
        } else {
            DropMode::Auto
        }
    }
}

/// Why dropping here does nothing.
#[derive(Clone, Copy, PartialEq, Debug)]
enum NoDrop {
    /// A folder can't go inside itself.
    IntoItself,
    /// Moving things to the folder they're already in.
    AlreadyThere,
    /// nothing can be added there now
    Cant(fsx::NoWrite),
}

/// Whether `item` and the folder `dest` are on one drive (Linux and macOS), so a move there is a rename. A share is
/// told by the network drive list, as a look could wait on a server; one that can't be looked at counts as another
/// drive, so a drop there copies and the original stays.
#[cfg(not(windows))]
fn same_device(item: &Path, dest: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (fsx::network_root_of(item), fsx::network_root_of(dest)) {
        (Some(a), Some(b)) => a == b,
        (None, None) => matches!((std::fs::symlink_metadata(item), std::fs::metadata(dest)), (Ok(a), Ok(b)) if a.dev() == b.dev()),
        _ => false,
    }
}

/// What dropping `srcs` on `dest` does, and to which of them.
fn drop_plan(srcs: &[PathBuf], dest: &Path, mode: DropMode) -> Result<(Op, Vec<PathBuf>), NoDrop> {
    let srcs: Vec<PathBuf> = srcs.iter().filter(|s| !fsx::same_path(s, dest) && !fsx::is_under(dest, s)).cloned().collect();
    if srcs.is_empty() {
        return Err(NoDrop::IntoItself);
    }
    // across drives a plain drop copies, like Explorer
    // c: and C:, \\server and \\SERVER are one drive
    #[cfg(windows)]
    let same_drive = {
        let drive = |p: &Path| p.components().next().map(|c| c.as_os_str().to_string_lossy().to_lowercase());
        srcs.iter().all(|s| drive(s) == drive(dest))
    };
    // every path starts at /, so the first item from each folder and the one they go to are asked which drive they're on
    #[cfg(not(windows))]
    let same_drive = {
        let mut from = None;
        srcs.iter().filter(|s| from.replace(s.parent()) != Some(s.parent())).all(|s| same_device(s, dest))
    };
    // a server is like a drive, and two of them are two
    let far = fsx::is_remote(dest) || srcs.iter().any(|s| fsx::is_remote(s));
    let same_drive = if far { srcs.iter().all(|s| crate::remote::one_server(s, dest)) } else { same_drive };
    let op = match mode {
        DropMode::Copy => Op::Copy,
        DropMode::Move => Op::Move,
        DropMode::Auto if same_drive => Op::Move,
        DropMode::Auto => Op::Copy,
    };
    if op == Op::Move && srcs.iter().all(|s| s.parent().is_some_and(|p| fsx::same_path(p, dest))) {
        return Err(NoDrop::AlreadyThere);
    }
    Ok((op, srcs))
}

#[derive(Clone)]
enum Act {
    OpenMany(Vec<PathBuf>),
    TerminalAt(PathBuf),
    PinTo(String, PathBuf),
    NewSectionWith(PathBuf),
    PasteInto(PathBuf),
    SetView(View),
    ToggleHidden,
    TogglePreview,
    OpenSettings(Option<settings_page::Page>),
    /// the tab with the downloads
    Downloads,
    /// the tab with the duplicates, of these folders when there are any
    Duplicates(Vec<PathBuf>),
    NativeProperties(PathBuf),
    /// mount a server address (Linux/macOS): url, user, password
    #[allow(dead_code)]
    ConnectServer(String, String, String),
    CustomizeMenu,
    Navigate(Loc),
    NavigateNewTab(Loc),
    /// a saved search, by its id; true for a tab of its own
    OpenSearch(String, bool),
    /// the search that's on takes the place of a saved one
    ChangeSearch(String),
    /// a folder in a new tab, with the item of that name selected
    OpenAt(PathBuf, Option<String>),
    Open(PathBuf),
    OpenWith(PathBuf),
    RunAdmin(PathBuf),
    Sandbox(Vec<PathBuf>),
    OpenLocation(PathBuf),
    Back,
    Forward,
    Up,
    Refresh,
    /// `same`: the folder of the tab in front, whatever new tabs open otherwise
    NewTab { same: bool },
    ReopenTab,
    CloseTab(usize),
    SwitchTab(usize),
    Copy,
    Cut,
    Paste,
    CopyPath,
    StartRename,
    /// a second folder beside the first, or not any more
    TwoPanes,
    NextPane,
    /// what's selected into the other pane's folder; true to move it
    Across(bool),
    /// an archive into a new folder beside it
    Extract(PathBuf),
    /// an archive, or things in one, into a folder that's asked for
    ExtractTo(Vec<PathBuf>),
    /// into an archive beside them, with this ending
    Pack(Vec<PathBuf>, &'static str),
    /// into one the dialog asks about
    PackAs(Vec<PathBuf>),
    /// the archive in front needs its password
    Unseal,
    CommitRename,
    Delete(bool),
    NewFolder,
    NewTextFile,
    NewFrom(crate::newitems::Template),
    /// an item of Windows's New menu, by its key there
    NewLikeWindows(String),
    Properties(PathBuf),
    NativeMenu(bool),
    Unpin(PathBuf),
    KeepLocal(bool),
    Terminal,
    /// the dialog for a network place
    AddPlace,
    /// what that asked about the server is answered, so it goes on
    PlaceAgain,
    /// what's in the way of the folder on a server that's in front
    AskServer,
    Disconnect(char),
    /// a stick, a disc or a disk on a cable, so it can be taken out
    Eject(char),
    SelectAll,
    Undo,
    /// `elevate`: the system does it, asking for administrator rights. `shelf`: they're from the shelf
    Drop { srcs: Vec<PathBuf>, dest: PathBuf, mode: DropMode, elevate: bool, shelf: bool },
    Shelf(shelf::Do),
    Git(git_ui::Do),
    Import(Vec<PathBuf>),
    ShellInvoke(u32),
    CopyContents(PathBuf),
    OpenTarget(PathBuf),
    NewWindow(PathBuf),
    RunCustom(usize),
    Sort(SortKey, Option<bool>),
    FoldersFirst(bool),
    ResetSort,
    ToggleDotfiles,
    /// the loading page's button: stop waiting
    CancelLoad,
    /// the failure page's button
    Retry,
    /// connect the mapped drive this folder is on, asking for a password if it takes one
    Reconnect,
    /// Windows's Credential Manager, where the passwords for servers are kept
    CredentialManager,
    /// Windows's prompt for a BitLocker drive's password
    Unlock(PathBuf),
    /// a tab to another place in the strip
    MoveTab(usize, usize),
    /// "No tabs" was just turned on: every tab but the one in front moves to a window of its own
    TabsToWindows,
    /// a tab dragged off the strip: to the Daleris window under the pointer, or to a window of its own
    TabOut(usize),
    ClearFilter,
}

enum Slot {
    Pending,
    Ready(TextureHandle),
    Failed,
}

struct Shot {
    path: PathBuf,
    frames: u32,
    requested: bool,
    /// test hook: more pictures on the way, at these frames, as `<name>-<frame>.png`
    more: Vec<u32>,
    saving: Option<u32>,
    /// Where the window's picture lands once egui has taken it.
    taken: Arc<std::sync::Mutex<Option<Arc<egui::ColorImage>>>>,
}

/// Where a right-click menu item goes: in the menu, in its "Show more options" submenu, or nowhere.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum MenuMode {
    Show,
    More,
    Hide,
}

impl MenuMode {
    fn word(self) -> &'static str {
        match self {
            MenuMode::Show => "show",
            MenuMode::More => "more",
            MenuMode::Hide => "hide",
        }
    }
    fn from_word(s: &str) -> Option<MenuMode> {
        Some(match s {
            "show" => MenuMode::Show,
            "more" => MenuMode::More,
            "hide" => MenuMode::Hide,
            _ => return None,
        })
    }
}

/// A command of the person's own, in the right-click menu or on the ribbon bar, e.g. `"C:\Tools\app.exe" {path}`.
#[derive(Clone)]
struct CustomCmd {
    label: String,
    command: String,
    /// all | files | folders | background | ext:jpg,png, or ribbon for one on the ribbon bar
    applies: String,
}

impl CustomCmd {
    /// What the right-click menu or the ribbon bar knows it by.
    fn key(&self) -> String {
        if self.on_bar() {
            return format!("{ON_BAR}{}", self.label.to_lowercase().replace('|', " "));
        }
        format!("custom:{}", self.label.to_lowercase())
    }

    fn on_bar(&self) -> bool {
        self.applies == "ribbon"
    }
}

/// A sidebar section: built-in ones ("quick", "cloud", "pc", "network") list live
/// places/drives plus pins, "searches" the saved searches; custom ones list only their pinned folders.
#[derive(Clone)]
struct SectionCfg {
    id: String,
    title: String,
    visible: bool,
    collapsed: bool,
    pins: Vec<PathBuf>,
}

impl SectionCfg {
    fn builtin(&self) -> bool {
        matches!(self.id.as_str(), "quick" | "cloud" | "pc" | "network" | saved_searches::SECTION)
    }
    fn accepts_pins(&self) -> bool {
        self.id == "quick" || !self.builtin()
    }
}

/// The built-in sections and their titles. The settings file keeps these in English; where a title is shown, one
/// the person hasn't renamed shows in the language shown (`tr_dyn`).
fn default_sections() -> Vec<SectionCfg> {
    [("quick", tx("Quick access")), ("cloud", tx("Cloud drives")), ("pc", tx("This PC")), ("network", tx("Network")), (saved_searches::SECTION, tx("Searches"))]
        .iter()
        .map(|(id, t)| SectionCfg { id: id.to_string(), title: t.to_string(), visible: true, collapsed: false, pins: Vec::new() })
        .collect()
}

/// The settings as they are, until they're on the disk; see `Settings::save_soon`.
static UNSAVED: std::sync::Mutex<Option<Unsaved>> = std::sync::Mutex::new(None);

/// Why a change of the settings couldn't be saved, until the window has seen it, and whether the one before it could.
static NOT_SAVED: std::sync::Mutex<Option<(String, bool)>> = std::sync::Mutex::new(None);

#[derive(Clone, PartialEq)]
struct Unsaved {
    text: String,
    /// the lines for the tabs when nothing else changed: the rest of the file stays as it is, as another window may
    /// have changed that
    tabs: Option<String>,
}

impl Unsaved {
    fn write(&self) {
        static FAILS: AtomicBool = AtomicBool::new(false);
        let there = self.tabs.as_ref().and_then(|tabs| Some(with_tabs(&sound_text(&Settings::file()?)?, tabs)));
        let done = Settings::write(there.as_ref().unwrap_or(&self.text));
        if self.tabs.is_none() {
            let failed_before = FAILS.swap(done.is_err(), Ordering::Relaxed);
            if let Err(e) = done {
                NOT_SAVED.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get_or_insert((e.to_string(), !failed_before));
            }
        }
    }
}

/// Adds a line to a settings file's text. A name can hold a line break, which would begin a line of its own, or not be
/// Unicode: such a line is written by `esc`, with a % after its key by which `load_from` knows.
fn put(out: &mut String, key: &str, value: impl AsRef<std::ffi::OsStr>) {
    let value = value.as_ref();
    match value.to_str().filter(|v| !v.contains(|c: char| c.is_control() && c != '\t')) {
        Some(v) => *out += &format!("{key}={v}\n"),
        None => *out += &format!("{key}%={}\n", esc(Path::new(value))),
    }
}

fn tab_lines(tabs: &[PathBuf]) -> String {
    let mut out = String::new();
    tabs.iter().for_each(|p| put(&mut out, "tab", p));
    out
}

/// A settings file's text with these tabs in place of its own.
fn with_tabs(text: &str, tabs: &str) -> String {
    text.lines().filter(|l| !l.starts_with("tab=") && !l.starts_with("tab%=")).flat_map(|l| [l, "\n"]).chain([tabs]).collect()
}

pub struct Settings {
    show_hidden: bool,
    /// names starting with a dot, whatever their attributes say
    hide_dotfiles: bool,
    /// the look: Windows Explorer's, or Daleris's own. It decides nothing else
    explorer: bool,
    /// what's behind the window, one of `policy::BACKGROUNDS`
    background: String,
    /// with Mica, a little of it through the tab in front and the address bar row, as in Explorer
    explorer_mica_bar: bool,
    /// open a tab when Windows opens a drive that was just connected, such as a USB stick. Windows only
    open_new_drives: bool,
    /// starting Daleris again opens a new window, not a tab in the open one. Windows only
    start_new_window: bool,
    /// the introduction comes up by itself on the first start
    intro: bool,
    /// it was there, or this isn't the first start
    intro_seen: bool,
    /// there was no settings file yet. Not saved
    fresh: bool,
    /// on network shares, leave a note while copying or moving, so other people's Daleris shows it
    share_marks: bool,
    /// what's done to files is written down, and for how many days that's kept, 0 for good
    history: bool,
    history_days: u32,
    /// addresses gone to and searches made are remembered, see `recents`
    recents: bool,
    searches: Vec<crate::saved_search::SavedSearch>,
    /// where downloads go, the system's Downloads folder when empty, and whether each type gets a folder in there
    downloads_folder: String,
    downloads_by_type: bool,
    downloads_at_once: u32,
    /// for one file
    downloads_connections: u32,
    /// in KB a second for all together, 0 for none
    downloads_limit: u32,
    /// the browsers' extension may hand downloads over, see `browser`
    browser_downloads: bool,
    /// how they're shown, one of `policy::DOWNLOAD_WINDOWS`
    download_window: String,
    /// Defender looks at each download before it's there. Windows only, as is the sandbox, which can have the internet
    check_downloads: bool,
    sandbox_network: bool,
    /// how long finished torrents are shared, one of `policy::SHARES`; how fast, in KB a second, 0 for no limit; and
    /// whether the router is asked for a port
    torrents_share: String,
    torrents_limit: u32,
    torrents_upnp: bool,
    /// the system opens magnet links and .torrent files with Daleris, see `links`
    torrents_links: bool,
    /// what Git has to say about the folders of a repository is shown, and which parts of it
    git: bool,
    git_marks: bool,
    git_branch: bool,
    git_hide_ignored: bool,
    git_network: bool,
    /// columns about each item's last commit
    git_col_message: bool,
    git_col_author: bool,
    git_col_date: bool,
    /// where repositories are cloned to, Projects in Home when empty
    git_projects: String,
    /// a clone goes into a folder there for its server and its owner
    git_sorted: bool,
    /// one that was just cloned is opened
    git_open: bool,
    /// ask the server now and then what's new
    git_fetch: bool,
    /// leaving a branch stashes what's changed, and coming back brings it back
    git_stay: bool,
    /// the servers of repositories, and what runs there when the person said so
    git_servers: Vec<(String, Option<crate::git::Kind>)>,
    /// repositories whose settings may have programs run, and which: see `git::trust`. Both written by `esc`
    git_trusted: BTreeMap<String, String>,
    /// where the window for file transfers comes up, one of `policy::PLACES`
    transfer_window: String,
    /// file transfers show in the status bar, whichever window started them
    transfer_bar: bool,
    /// the activity center beside the search box; without it, progress is in the status bar
    activity: bool,
    /// how large the list and the large icons are drawn, in percent
    zoom_details: u16,
    zoom_icons: u16,
    /// the sort a folder gets until someone chooses one for it
    sort_key: SortKey,
    sort_asc: bool,
    dirs_first: bool,
    /// Downloads gets its own order out of the box
    downloads_newest: bool,
    /// what was chosen per folder, by `folder_key`
    folder_sorts: BTreeMap<String, SortSpec>,
    /// folders where "Folders first" was switched in the Sort menu, and to what
    folder_firsts: BTreeMap<String, bool>,
    show_preview: bool,
    show_ext: bool,
    view: View,
    tabs: Vec<PathBuf>,
    menu_rules: HashMap<String, (MenuMode, String)>,
    /// user order of right-click menu items (keys), with their own dividers once one was touched
    menu_order: Vec<String>,
    /// their own submenus there, or None while they haven't made or changed any
    menu_groups: Option<Vec<menu_layout::MenuGroup>>,
    /// the icons they gave their commands and groups, by key: the name of one of Daleris's, the text of an SVG, or
    /// nothing for the automatic one where an administrator has set another as the default
    menu_icons: BTreeMap<String, String>,
    /// the keys of the commands they gave others, by the command's id, see `shortcuts`
    shortcuts: BTreeMap<&'static str, Vec<shortcuts::Combo>>,
    custom: Vec<CustomCmd>,
    /// 0 = follow Windows, 1 = dark, 2 = light
    theme: u8,
    /// the language text is shown in: "system" for the system's, or "en", "de", "it", see `i18n::CHOICES`
    language: String,
    /// index into ACCENTS; ACCENTS.len() = Windows accent colour
    accent: usize,
    /// "system", "flat" (Objects), "sheets", "phosphor", or the name of a folder in the icon packs folder
    icon_pack: String,
    /// Daleris's own icon, by its id in `theme::LOGOS`
    app_icon: String,
    /// folders with a well-known name, such as AppData, Games or .git, have an icon of their own. Not with Windows's icons
    named_folders: bool,
    /// with the Windows icons, whose icon a folder with a well-known name has, one of `policy::GAPS`
    folder_pack: String,
    /// with a pack of one's own on Windows: personal folders, drives and the like keep Windows's icons
    system_places: bool,
    /// and which files keep theirs, one of `policy::FILE_ICONS`
    file_icons: String,
    /// one of `policy::BADGES`
    badges: String,
    /// with the Windows icons: whose icon files get that Windows has only a blank page for, one of `policy::GAPS`
    icon_gaps: String,
    /// 0 compact, 1 normal, 2 comfortable
    density: u8,
    title_custom: bool,
    title_logo: bool,
    /// the buttons at its end on Linux, one of `policy::BUTTONS`
    window_buttons: String,
    title_name: bool,
    title_gear: bool,
    title_downloads: bool,
    /// whether Settings offers to set everything back
    factory_reset: bool,
    /// the logo and name in the title bar open Settings, in place of the settings button
    title_brand_settings: bool,
    /// where a new tab opens: "thispc" (the default), "home", "same" (the folder of the tab in front) or a folder's path
    new_tab: String,
    sections: Vec<SectionCfg>,
    side_hidden: HashSet<String>,
    side_order: HashMap<String, Vec<String>>,
    /// the servers someone added, without their passwords
    servers: Vec<crate::remote::Place>,
    restore_tabs: bool,
    /// every folder in a window of its own, and no tab strip
    no_tabs: bool,
    /// a second folder beside the first
    two_panes: bool,
    /// ZIP, 7z, RAR and tar open like folders
    open_archives: bool,
    auto_update: bool,
    /// use the Windows Properties dialog instead of ours
    native_props: bool,
    /// show each folder's total size (counted in the background)
    folder_sizes: bool,
    /// ... on network drives too, where counting walks every folder below on the server
    folder_sizes_network: bool,
    /// details-view column widths you set (column id to width)
    col_w: HashMap<String, f32>,
    /// how wide someone made the preview pane
    preview_w: Option<f32>,
    /// search box 'Subfolders' switch (on = search every folder below)
    nested_search: bool,
    /// ... on network drives too, where it lists every folder below on the server
    nested_search_network: bool,
    /// search box '.*' switch: the whole search text is a regular expression
    regex_search: bool,
    /// search box switch for the text of files: words are looked for there as well as in names
    search_inside: bool,
    /// no subfolders switch in the search box, as in Explorer; "Search subfolders too" still decides
    search_hide_sub: bool,
    /// no regular expression switch in the search box, as in Explorer
    search_hide_regex: bool,
    /// no switch for the text of files in the search box
    search_hide_inside: bool,
    /// no help button (?) in the search box, as in Explorer
    search_hide_help: bool,
    /// what search never finds: a tick for each item of the ready-made groups, in the order of `search::SKIP_GROUPS`
    skip_groups: Vec<Vec<bool>>,
    skip_hidden: bool,
    skip_system: bool,
    /// the person's own lists. What an administrator adds stays in the policy, see `search_skip`.
    skip_folders: Vec<String>,
    skip_names: Vec<String>,
    skip_types: Vec<String>,
    skip_patterns: Vec<String>,
    /// how far one can see through the window when its background is that, in percent, and whether what's behind it is blurred
    window_clear: u16,
    /// whether things move, one of `motion::CHOICES`
    animations: String,
    window_frost: bool,
    /// how far one can see through menus, and how blurred that is, in percent
    menu_clear: u16,
    menu_blur: u16,
    /// over a window one can see through, menus are as clear as that and fully blurred
    menu_match: bool,
    /// the ribbon bar: the items on each side, left to right, and the ones switched off
    ribbon_left: Vec<String>,
    ribbon_right: Vec<String>,
    ribbon_hidden: HashSet<String>,
    /// the ribbon bar's commands in their colours, as Explorer's
    ribbon_colours: bool,
    /// the Windows Explorer switches. See integration_page.rs.
    exp_folders: bool,
    exp_win_e: bool,
    exp_win_e_hook: bool,
    exp_select: bool,
    exp_single: bool,
    exp_dialogs: bool,
    exp_jump: bool,
    exp_dialog_log: bool,
    /// a window kept ready for Win + E, while a Win + E switch is on
    exp_ready: bool,
    /// apps that keep the Windows file dialog, separated by |
    exp_exclude: String,
    /// lines of the settings file for values a policy fixes right now, written back unchanged
    kept: Vec<String>,
}

/// Everything the ribbon bar can show: id, icon, name in Settings.
const RIBBON_ITEMS: [(&str, &str, &str); 21] = [
    ("new", I_ADD, tx("New")),
    ("sep1", I_GRIP, tx("Divider")),
    ("cut", I_CUT, tx("Cut")),
    ("copy", I_COPY, tx("Copy")),
    ("paste", I_PASTE, tx("Paste")),
    ("rename", I_RENAME, tx("Rename")),
    ("delete", I_DELETE, tx("Delete")),
    ("sep2", I_GRIP, tx("Divider")),
    ("sort", I_SORT, tx("Sort")),
    ("filter", I_FILTER, tx("Filter")),
    ("view", I_LIST, tx("View")),
    ("git", I_BRANCH, tx("Git branch")),
    ("more", I_MORE, tx("Three dots (menu for this folder)")),
    ("terminal", I_TERMINAL, tx("Open in Terminal")),
    ("hidden", I_EYE, tx("Show hidden items")),
    ("panes", I_PANES, tx("Two panes")),
    ("shelf", I_SHELF, tx("Shelf")),
    ("downloads", I_DOWNLOAD, tx("Downloads")),
    ("preview", I_PANE, tx("Preview pane")),
    ("duplicates", I_SAME, tx("Find duplicates")),
    ("clone", I_BRANCH, tx("Clone repository")),
];
/// The key of one's own command on the ribbon bar begins with this.
const ON_BAR: &str = "bar:";

/// A divider of the ribbon bar. The first two are always there, on it or not; the others come and go.
fn is_bar_divider(id: &str) -> bool {
    id.strip_prefix("sep").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Not on the bar until someone puts them there, see `fix_ribbon`.
const RIBBON_EXTRA: [&str; 3] = ["duplicates", "clone", "downloads"];
/// The branch is only there in a repository, so it's the last: nothing moves when it comes and goes.
const RIBBON_LEFT: [&str; 12] = ["new", "sep1", "cut", "copy", "paste", "rename", "delete", "sep2", "sort", "filter", "view", "git"];
/// The preview pane's button is over the pane, at the window's edge.
const RIBBON_RIGHT: [&str; 6] = ["more", "terminal", "hidden", "panes", "shelf", "preview"];

/// The smallest and the largest the files can be drawn, in percent.
const ZOOM: (u16, u16) = (60, 300);

/// A zoom from its text, within what there is; as it comes when it isn't a number.
fn zoom_from(v: &str) -> u16 {
    v.trim().parse::<u32>().map_or(100, |z| z.clamp(ZOOM.0.into(), ZOOM.1.into()) as u16)
}

/// Test hook: DALERIS_TEST_SETTINGS=1 makes a screenshot run read and write the settings file like a
/// normal run (point APPDATA at a scratch folder first).
/// A number from a test hook's environment variable.
fn test_number(name: &str, default: u32) -> u32 {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

fn test_real_settings() -> bool {
    std::env::var_os("DALERIS_TEST_SETTINGS").is_some()
}

/// The settings from before they were reset.
const BEFORE_RESET: &str = "settings-before-reset.txt";

/// Top of the settings file. Holds no equals sign, as lines without one are skipped when reading.
const SETTINGS_HEADER: &str = "# Daleris settings. Open windows read this file again when they get focus.\n"; // i18n-ignore: settings file comment, read by people who edit the file

/// How a This PC tab is written in the settings file.
const THIS_PC_TAB: &str = "::thispc";

/// Should the window start without the Windows frame (our own title bar)?
/// Decided before the window exists so the frame never has to be swapped at start-up.
/// How soon after a drive is connected Windows's opening it counts as that, not as someone opening it.
#[cfg(windows)]
const NEW_DRIVE: Duration = Duration::from_secs(20);

/// Whether starting Daleris again, from Start or the taskbar, opens a window of its own rather than a tab in the open one.
#[cfg(windows)]
pub fn starts_in_new_window() -> bool {
    Settings::load().start_new_window
}

/// Windows opening a drive because it was just connected, when the person turned that off in Settings.
#[cfg(windows)]
pub fn unwanted_new_drive(dir: &Path) -> bool {
    !Settings::load().open_new_drives && is_new_drive(dir)
}

#[cfg(windows)]
fn is_new_drive(dir: &Path) -> bool {
    dir.parent().is_none() && fsx::connected_for(dir).is_some_and(|d| d < NEW_DRIVE)
}

/// Whether the window is made so that one could see through it. It can't be changed while it's open, so it always is
/// where that costs nothing: macOS and Wayland are told when it's solid after all.
pub fn starts_see_through() -> bool {
    let s = Settings::load();
    s.clear() > 0 || (s.wants_mica() && shell::has_mica()) || cfg!(target_os = "macos") || (cfg!(not(windows)) && std::env::var_os("WAYLAND_DISPLAY").is_some_and(|d| !d.is_empty()))
}

/// The logo of the settings file, before the first window has it as its icon.
pub fn choose_logo(screenshot: bool) {
    if !screenshot || test_real_settings() {
        set_logo(&Settings::load().app_icon);
    }
}

pub fn starts_with_custom_titlebar(screenshot: bool) -> bool {
    if std::env::var("DALERIS_TEST_NATIVE_TITLE").is_ok() {
        return false;
    }
    if screenshot && !test_real_settings() {
        Settings::defaults().title_custom
    } else {
        Settings::load().title_custom
    }
}

/// What a button in Settings > General leaves as it is.
const KEEP: &str = "\0";

/// The buttons in Settings > General, in the order of the columns of `PRESETS`.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Preset {
    /// as close to Windows Explorer as it gets
    Explorer,
    /// Explorer's look, with everything Daleris can do
    Enhanced,
    /// Daleris's look on Mica. Only offered where there is Mica
    Mica,
    Daleris,
}

/// What each button sets, by settings file key. Each is a setting that stands on its own.
const PRESETS: [(&str, [&str; 4]); 24] = [
    ("look", ["explorer", "explorer", "daleris", "daleris"]),
    ("theme", ["0", "0", KEEP, KEEP]),
    ("accent2", ["7", "7", KEEP, KEEP]),
    ("background", if cfg!(windows) { ["mica", "mica", "mica", "solid"] } else { ["solid"; 4] }),
    ("explorer_mica_bar", ["1", "1", "1", KEEP]),
    ("iconpack", ["system"; 4]),
    ("density", ["0", "0", "1", "1"]),
    ("title_logo", ["0", "1", "1", "1"]),
    ("title_name2", ["0"; 4]),
    ("title_downloads", ["0", "1", "1", "1"]),
    ("search_hide_sub", ["1"; 4]),
    ("search_hide_regex", ["1"; 4]),
    ("search_hide_inside", ["1", "0", "0", "0"]),
    ("search_hide_help", ["1"; 4]),
    // what runs: Explorer's window, the activity center alone, or both
    ("activity", ["0", "1", "1", "1"]),
    ("transfer_window", ["float", "none", "float", "float"]),
    ("transfer_bar", ["0", "1", "1", "1"]),
    ("native_props", ["1", "0", "0", "0"]),
    ("preview", ["0", "1", "1", "1"]),
    ("folder_sizes", ["0", "1", "1", "1"]),
    ("git", ["0", "1", "1", "1"]),
    ("git_marks", [KEEP, "1", "1", "1"]),
    ("git_branch", [KEEP, "1", "1", "1"]),
    ("rhide", ["filter|git|terminal|hidden|panes|shelf|downloads|duplicates|clone", "duplicates|clone|downloads", "duplicates|clone|downloads", "duplicates|clone|downloads"]),
];

impl Preset {
    /// Those there are here, each with its name and what it does.
    fn offered() -> impl Iterator<Item = (Preset, &'static str, &'static str)> {
        [
            (Preset::Explorer, tr("Windows Explorer"), tr("As close to Windows Explorer as it gets: its look, its window for copying, and none of the extras such as the activity button, Git, folder sizes and the preview pane.")),
            (Preset::Enhanced, tr("Windows Explorer, enhanced"), tr("Windows Explorer's look with everything Daleris can do. Copying shows in the activity button, not in a window of its own.")),
            (Preset::Mica, tr("Daleris with Mica"), tr("Daleris's own look, with Windows's Mica as the window background.")),
            (Preset::Daleris, "Daleris", tr("Daleris's own look with a solid window background.")), // i18n-ignore: the app's name
        ]
        .into_iter()
        .filter(|p| p.0 != Preset::Mica || shell::has_mica())
    }
}

impl Settings {
    fn defaults() -> Settings {
        Settings {
            show_hidden: false,
            hide_dotfiles: true,
            explorer: cfg!(windows),
            background: if cfg!(windows) { "mica" } else { "solid" }.into(),
            explorer_mica_bar: true,
            open_new_drives: true,
            start_new_window: true,
            intro: true,
            intro_seen: true,
            fresh: false,
            share_marks: false,
            history: true,
            history_days: 90,
            recents: true,
            searches: Vec::new(),
            downloads_folder: String::new(),
            downloads_by_type: false,
            downloads_at_once: 3,
            downloads_connections: 6,
            downloads_limit: 0,
            torrents_share: "off".into(),
            torrents_limit: 0,
            torrents_upnp: false,
            torrents_links: false,
            download_window: policy::DOWNLOAD_WINDOWS[0].into(),
            check_downloads: true,
            sandbox_network: false,
            // the browsers know one Daleris, and that's the released one unless somebody says otherwise
            browser_downloads: daleris_integration::app::NIGHTLY.is_none(),
            git: true,
            git_marks: true,
            git_branch: true,
            git_hide_ignored: false,
            git_network: false,
            git_col_message: false,
            git_col_author: false,
            git_col_date: false,
            git_projects: String::new(),
            git_sorted: false,
            git_open: true,
            git_fetch: false,
            git_stay: false,
            git_servers: Vec::new(),
            git_trusted: BTreeMap::new(),
            transfer_window: policy::PLACES[0].into(),
            transfer_bar: true,
            activity: true,
            zoom_details: 100,
            zoom_icons: 100,
            sort_key: SortKey::Name,
            sort_asc: true,
            dirs_first: true,
            downloads_newest: true,
            folder_sorts: BTreeMap::new(),
            folder_firsts: BTreeMap::new(),
            show_preview: true,
            show_ext: true,
            view: View::Details,
            tabs: Vec::new(),
            menu_rules: HashMap::new(),
            menu_order: Vec::new(),
            menu_groups: None,
            menu_icons: BTreeMap::new(),
            shortcuts: BTreeMap::new(),
            custom: Vec::new(),
            theme: 0,
            language: "system".into(),
            accent: ACCENTS.len(),
            icon_pack: if prefers_bundled_icons() { "flat" } else { "system" }.into(),
            named_folders: true,
            folder_pack: policy::GAPS[0].into(),
            system_places: false,
            file_icons: policy::FILE_ICONS[0].into(),
            badges: policy::BADGES[0].into(),
            icon_gaps: policy::GAPS[0].into(),
            app_icon: LOGOS[0].0.into(),
            density: if cfg!(windows) { 0 } else { 1 },
            title_custom: true,
            window_buttons: policy::BUTTONS[0].into(),
            title_logo: true,
            title_name: false,
            title_gear: true,
            title_downloads: true,
            factory_reset: true,
            title_brand_settings: false,
            new_tab: "thispc".into(),
            sections: default_sections(),
            side_hidden: HashSet::new(),
            side_order: HashMap::new(),
            servers: Vec::new(),
            restore_tabs: false,
            no_tabs: false,
            two_panes: false,
            open_archives: true,
            auto_update: true,
            native_props: false,
            folder_sizes: true,
            folder_sizes_network: false,
            col_w: HashMap::new(),
            preview_w: None,
            nested_search: true,
            nested_search_network: false,
            regex_search: false,
            search_inside: false,
            search_hide_sub: true,
            search_hide_regex: true,
            search_hide_inside: false,
            search_hide_help: true,
            // all of it but cloud folders, which hold the person's own files
            skip_groups: search::SKIP_GROUPS.iter().enumerate().map(|(g, (key, ..))| vec![*key != "search_skip_cloud"; search::group_items(g).len()]).collect(),
            skip_hidden: true,
            skip_system: true,
            skip_folders: Vec::new(),
            skip_names: Vec::new(),
            skip_types: Vec::new(),
            skip_patterns: Vec::new(),
            window_clear: 50,
            animations: crate::motion::CHOICES[0].into(),
            window_frost: true,
            menu_clear: 0,
            menu_blur: 60,
            menu_match: true,
            ribbon_left: RIBBON_LEFT.iter().map(|s| s.to_string()).collect(),
            ribbon_right: RIBBON_RIGHT.iter().map(|s| s.to_string()).collect(),
            ribbon_hidden: HashSet::new(),
            ribbon_colours: true,
            exp_folders: false,
            exp_win_e: false,
            exp_win_e_hook: false,
            exp_select: false,
            exp_single: false,
            exp_dialogs: false,
            exp_jump: false,
            exp_dialog_log: false,
            exp_ready: true,
            exp_exclude: String::new(),
            kept: Vec::new(),
        }
    }

    /// What one side of the ribbon bar shows: no switched-off items, and no divider at
    /// the start, at the end or right after another divider.
    fn ribbon_shown(&self, side: &[String]) -> Vec<String> {
        let mut v: Vec<String> = Vec::new();
        for id in side {
            if self.ribbon_hidden.contains(id) || (id == "more" && !cfg!(windows)) {
                continue;
            }
            if id.starts_with("sep") && v.last().is_none_or(|l| l.starts_with("sep")) {
                continue;
            }
            v.push(id.clone());
        }
        if v.last().is_some_and(|l| l.starts_with("sep")) {
            v.pop();
        }
        v
    }

    /// Keep each item on the bar exactly once, whatever the settings file says.
    /// A layout fixed by policy shows only what it lists.
    fn fix_ribbon(&mut self) {
        let own: Vec<String> = if policy::current().no_custom_commands { Vec::new() } else { self.commands().iter().filter(|c| c.on_bar()).map(CustomCmd::key).collect() };
        let known = |id: &String| RIBBON_ITEMS.iter().any(|(k, _, _)| k == id) || is_bar_divider(id) || own.contains(id);
        let mut seen: HashSet<String> = HashSet::new();
        self.ribbon_left.retain(|id| known(id) && seen.insert(id.clone()));
        self.ribbon_right.retain(|id| known(id) && seen.insert(id.clone()));
        let pol = policy::current();
        if pol.has_fixed("rleft") || pol.has_fixed("rright") {
            return;
        }
        for id in RIBBON_LEFT {
            if !seen.contains(id) {
                self.ribbon_left.push(id.to_string());
            }
        }
        // one's own go to the end of the left side, before the branch, which comes and goes
        let at = self.ribbon_left.len() - usize::from(self.ribbon_left.last().is_some_and(|l| l == "git"));
        self.ribbon_left.splice(at..at, own.iter().filter(|id| seen.insert(id.to_string())).cloned());
        self.ribbon_hidden.retain(|id| RIBBON_ITEMS.iter().any(|(k, _, _)| k == id) || own.contains(id));
        // new ones go before the preview pane's button where that's the last
        let add = |right: &mut Vec<String>, id: &str| {
            let at = right.len() - usize::from(right.last().is_some_and(|l| l == "preview"));
            right.insert(at, id.into());
        };
        for id in RIBBON_RIGHT.into_iter().filter(|id| !seen.contains(*id)) {
            add(&mut self.ribbon_right, id);
        }
        for id in RIBBON_EXTRA.into_iter().filter(|id| !seen.contains(*id)) {
            add(&mut self.ribbon_right, id);
            self.ribbon_hidden.insert(id.into());
        }
    }

    /// Up to version 1 of the settings file, buttons that were added came after the preview pane's. Where nobody has moved
    /// the others about, it goes to the end; an order somebody made stays.
    fn preview_to_the_edge(&mut self) {
        let added = |id: &String| matches!(id.as_str(), "shelf" | "downloads") || RIBBON_EXTRA.contains(&id.as_str());
        if self.ribbon_right.iter().filter(|id| !added(id)).eq(["more", "terminal", "hidden", "panes", "preview"].iter()) {
            self.ribbon_right.retain(|id| id != "preview");
            self.ribbon_right.push("preview".into());
        }
    }

    /// The custom commands in force: an administrator's fixed list, or the person's own.
    fn commands(&self) -> Vec<CustomCmd> {
        match policy::current().fixed_value(policy::COMMANDS) {
            Some(v) => policy::commands(v).into_iter().map(|(label, applies, command)| CustomCmd { label, command, applies }).collect(),
            None => self.custom.clone(),
        }
    }

    /// Sidebar pins from a policy: each in its section, or in Quick access if there's no such section.
    fn set_pins(&mut self, text: &str) {
        for sec in &mut self.sections {
            sec.pins.clear();
        }
        for (id, path) in policy::pins(text) {
            let id = if self.sections.iter().any(|s| s.id == id) { id } else { "quick".to_string() };
            if let Some(sec) = self.section_mut(&id) {
                sec.pins.push(path);
            }
        }
    }

    /// Sidebar sections in a policy's order. Sections it doesn't name keep their order after those it does.
    fn order_sections(&mut self, text: &str) {
        let order = policy::list(text);
        self.sections.sort_by_key(|s| order.iter().position(|id| *id == s.id).unwrap_or(order.len()));
    }

    /// How far one can see through the window, in percent: not at all with another background.
    fn clear(&self) -> u16 {
        if self.background == "clear" { self.window_clear } else { 0 }
    }

    /// Whether menus take their look from the window: it's wanted, and there's something to take.
    fn menus_match(&self) -> bool {
        self.menu_match && self.clear() > 0 && crate::theme::can_see_through()
    }

    /// Mica wanted behind the tab strip. Windows only.
    fn wants_mica(&self) -> bool {
        cfg!(windows) && self.background == "mica"
    }

    /// Sets what a button in Settings > General does, as if each were changed by hand: nothing remembers which was
    /// pressed, and what a policy fixes stays as it is.
    fn preset(&mut self, which: Preset) {
        self.preset_but(which, |_| false);
    }

    /// What a new Daleris starts with. Nobody chose it, so what an administrator suggests goes first.
    fn first_preset(&mut self) {
        let pol = policy::current();
        self.preset_but(Preset::Enhanced, |k| pol.recommended_value(k).is_some());
    }

    fn preset_but(&mut self, which: Preset, stays: impl Fn(&str) -> bool) {
        let pol = policy::current();
        for (k, values) in PRESETS {
            let v = values[which as usize];
            if v == KEEP || pol.is_fixed(k) || stays(k) {
                continue;
            }
            // the person's own commands that aren't on the ribbon bar stay off it
            let own: Vec<String> = if k == "rhide" { self.ribbon_hidden.iter().filter(|id| id.starts_with(ON_BAR)).cloned().collect() } else { Vec::new() };
            self.set_value(k, v);
            self.ribbon_hidden.extend(own);
        }
    }

    fn pack(&self) -> &str {
        &self.icon_pack
    }

    /// Daleris's pack for the files Windows has no icon for, when the Windows icons are in use and that's wanted.
    fn gap_pack(&self) -> Option<&str> {
        (self.pack() == "system" && self.icon_gaps != policy::GAPS[0]).then_some(self.icon_gaps.as_str())
    }

    fn shows_logo(&self) -> bool {
        self.title_logo
    }

    fn shows_name(&self) -> bool {
        self.title_name
    }

    /// The logo and name are the settings button: only while one of them is in the Daleris title bar.
    fn brand_opens_settings(&self) -> bool {
        self.title_brand_settings && self.title_custom && (self.title_logo || self.title_name)
    }

    /// The settings button in the title bar, unless the logo and name stand in for it
    fn shows_gear(&self) -> bool {
        // there's always one way to Settings to click on, unless an administrator took it away
        !self.brand_opens_settings() && (self.title_gear || !policy::is_fixed("title_gear"))
    }

    /// The buttons for pages, beside the window's own.
    fn title_glyphs(&self) -> impl DoubleEndedIterator<Item = &'static str> {
        [(self.title_downloads, I_DOWNLOAD), (self.shows_gear(), I_SETTINGS)].into_iter().filter(|b| b.0).map(|b| b.1)
    }

    /// "Hide dotfiles" only means something on Windows: on Linux and macOS a leading dot is what makes a name hidden,
    /// so "Show hidden items" already covers them there.
    fn hides_dotfiles(&self) -> bool {
        cfg!(windows) && self.hide_dotfiles
    }

    /// Is the size of the folder `dir` counted? On network drives only when asked for, as counting walks the server.
    fn counts_size_of(&self, dir: &Path) -> bool {
        self.folder_sizes && (self.folder_sizes_network || !fsx::is_network_path(dir)) && !fsx::is_shell(dir) && !fsx::is_remote(dir)
    }

    fn density(&self) -> u8 {
        self.density
    }

    fn row_h(&self) -> f32 {
        (by_look([24.0, 28.0, 34.0], [28.0, 32.0, 36.0])[self.density().min(2) as usize] * self.zoom()).round()
    }

    /// How large the files are drawn in the view in use: 1 is as they come.
    fn zoom(&self) -> f32 {
        f32::from(if self.view == View::Icons { self.zoom_icons } else { self.zoom_details }) / 100.0
    }

    /// The settings file key of the zoom of the view in use.
    fn zoom_key(&self) -> &'static str {
        if self.view == View::Icons { "zoom_icons" } else { "zoom_details" }
    }

    /// Zooms the view in use by `steps` of ten percent, or back to as it comes with none. Whether anything changed.
    fn zoom_by(&mut self, steps: i32) -> bool {
        if policy::is_fixed(self.zoom_key()) {
            return false;
        }
        let z = if self.view == View::Icons { &mut self.zoom_icons } else { &mut self.zoom_details };
        let before = *z;
        // onto whole steps, also from what a settings file or a policy says
        *z = if steps == 0 { 100 } else { ((i32::from(*z) + steps * 10) / 10 * 10).clamp(i32::from(ZOOM.0), i32::from(ZOOM.1)) as u16 };
        *z != before
    }

    /// Sets the zoom of the view in use, in percent. Whether that changed it.
    fn zoom_to(&mut self, percent: u16) -> bool {
        if policy::is_fixed(self.zoom_key()) {
            return false;
        }
        let z = if self.view == View::Icons { &mut self.zoom_icons } else { &mut self.zoom_details };
        std::mem::replace(z, percent.clamp(ZOOM.0, ZOOM.1)) != *z
    }

    fn palette(&self) -> Palette {
        let mut p = self.colours();
        // Mica shows where the tab strip leaves its background empty
        if self.wants_mica() && crate::theme::can_see_through() {
            (p.chrome, p.behind) = (Color32::TRANSPARENT, Color32::TRANSPARENT);
            // Explorer's layer over Mica Alt, WinUI's LayerOnMicaBaseAlt: it lets a little through
            if self.explorer_mica_bar {
                p.top = if p.dark { Color32::from_rgba_unmultiplied(0x3a, 0x3a, 0x3a, 0x73) } else { Color32::from_rgba_unmultiplied(0xff, 0xff, 0xff, 0xb3) };
                // and its address and search boxes on that, WinUI's ControlFillColorDefault
                p.field = if p.dark { Color32::from_rgba_unmultiplied(0xff, 0xff, 0xff, 0x0f) } else { Color32::from_rgba_unmultiplied(0xff, 0xff, 0xff, 0xb3) };
            }
        }
        if self.clear() > 0 && crate::theme::can_see_through() {
            // some of it stays, or the text would be gone over a picture
            return p.see_through(1.0 - 0.9 * f32::from(self.clear()) / 100.0);
        }
        p
    }

    fn colours(&self) -> Palette {
        let dark = match self.theme {
            0 => system_dark(),
            2 => false,
            _ => true,
        };
        let accent = match ACCENTS.get(self.accent) {
            Some(a) => {
                if dark {
                    a.1
                } else {
                    a.2
                }
            }
            None => system_accent().unwrap_or(if dark { ACCENTS[0].1 } else { ACCENTS[0].2 }),
        };
        Self::look(self.explorer, dark, accent)
    }

    /// The colours of a look.
    fn look(explorer: bool, dark: bool, accent: Color32) -> Palette {
        if explorer { Palette::explorer(dark, accent) } else { Palette::new(dark, accent) }
    }

    fn section_mut(&mut self, id: &str) -> Option<&mut SectionCfg> {
        self.sections.iter_mut().find(|s| s.id == id)
    }

    fn is_pinned(&self, p: &Path) -> bool {
        self.sections.iter().any(|s| s.pins.iter().any(|x| fsx::same_path(x, p)))
    }
    fn file() -> Option<PathBuf> {
        config_dir().map(|d| d.join("settings.txt"))
    }
    /// Set one simple value from its text in the settings file; false if `k` is not one of them.
    fn set_value(&mut self, k: &str, v: &str) -> bool {
        let on = v == "1";
        let list = || v.split('|').map(str::trim).filter(|k| !k.is_empty()).map(String::from);
        if let Some(i) = search::SKIP_GROUPS.iter().position(|g| g.0 == k) {
            self.skip_groups[i] = search::group_ticks(i, v);
            return true;
        }
        match k {
            "hidden" => self.show_hidden = on,
            "hide_dots" => self.hide_dotfiles = on,
            "look" => self.explorer = if policy::LOOKS.contains(&v) { v == "explorer" } else { cfg!(windows) },
            "background" => self.background = if policy::BACKGROUNDS.contains(&v) { v.to_string() } else { "solid".into() },
            "explorer_mica_bar" => self.explorer_mica_bar = on,
            "open_new_drives" => self.open_new_drives = on,
            "start_new_window" => self.start_new_window = on,
            "intro" => self.intro = on,
            "share_marks" => self.share_marks = on,
            "history" => self.history = on,
            "history_days" => self.history_days = v.parse().unwrap_or(90),
            "recents" => self.recents = on,
            // an administrator's can have %USERPROFILE% in it
            "downloads_folder" => self.downloads_folder = policy::expand(v.trim()),
            "downloads_by_type" => self.downloads_by_type = on,
            "downloads_at_once" => self.downloads_at_once = v.parse().unwrap_or(3).clamp(1, downloads_page::MOST_AT_ONCE),
            "downloads_connections" => self.downloads_connections = v.parse().unwrap_or(6).clamp(1, downloads_page::MOST_CONNECTIONS),
            "downloads_limit" => self.downloads_limit = v.parse().unwrap_or(0).min(downloads_page::MOST_LIMIT),
            "torrents_share" => self.torrents_share = policy::SHARES.iter().find(|s| **s == v).unwrap_or(&"off").to_string(),
            "torrents_limit" => self.torrents_limit = v.parse().unwrap_or(0).min(downloads_page::MOST_LIMIT),
            "torrents_upnp" => self.torrents_upnp = on,
            "torrents_links" => self.torrents_links = on,
            "browser_downloads" => self.browser_downloads = on,
            "check_downloads" => self.check_downloads = on,
            "sandbox_network" => self.sandbox_network = on,
            "download_window" => self.download_window = policy::DOWNLOAD_WINDOWS.iter().find(|s| **s == v).unwrap_or(&policy::DOWNLOAD_WINDOWS[0]).to_string(),
            "git" => self.git = on,
            "git_marks" => self.git_marks = on,
            "git_branch" => self.git_branch = on,
            "git_hide_ignored" => self.git_hide_ignored = on,
            "git_network" => self.git_network = on,
            "git_col_message" => self.git_col_message = on,
            "git_col_author" => self.git_col_author = on,
            "git_col_date" => self.git_col_date = on,
            "git_projects" => self.git_projects = policy::expand(v.trim()),
            "git_sorted" => self.git_sorted = on,
            "git_open" => self.git_open = on,
            "git_fetch" => self.git_fetch = on,
            "git_stay" => self.git_stay = on,
            "git_servers" => self.git_servers = git_ui::servers(v),
            "transfer_window" => self.transfer_window = if policy::PLACES.contains(&v) { v.to_string() } else { policy::PLACES[0].into() },
            "transfer_bar" => self.transfer_bar = on,
            "activity" => self.activity = on,
            "sort_key" => self.sort_key = SortKey::from_word(v).unwrap_or(SortKey::Name),
            "sort_asc" => self.sort_asc = on,
            "dirs_first" => self.dirs_first = on,
            "downloads_newest" => self.downloads_newest = on,
            "preview" => self.show_preview = on,
            "ext" => self.show_ext = on,
            "view" => self.view = if v == "icons" { View::Icons } else { View::Details },
            "theme" => self.theme = v.parse().ok().filter(|t| *t <= 2).unwrap_or(0),
            "language" => self.language = if crate::i18n::CHOICES.iter().any(|(c, _)| *c == v) { v.to_string() } else { "system".into() },
            "accent2" => self.accent = v.parse().unwrap_or(ACCENTS.len()).min(ACCENTS.len()),
            "native_props" => self.native_props = on,
            "folder_sizes" => self.folder_sizes = on,
            "folder_sizes_network" => self.folder_sizes_network = on,
            "nested_search" => self.nested_search = on,
            "nested_search_network" => self.nested_search_network = on,
            "regex_search" => self.regex_search = on,
            "search_inside" => self.search_inside = on,
            "search_hide_sub" => self.search_hide_sub = on,
            "search_hide_regex" => self.search_hide_regex = on,
            "search_hide_inside" => self.search_hide_inside = on,
            "search_hide_help" => self.search_hide_help = on,
            "search_skip_hidden" => self.skip_hidden = on,
            "search_skip_system" => self.skip_system = on,
            policy::SKIP_FOLDERS => self.skip_folders = policy::items(k, v),
            policy::SKIP_NAMES => self.skip_names = policy::items(k, v),
            policy::SKIP_TYPES => self.skip_types = policy::items(k, v).iter().filter_map(|t| search::file_type(t)).collect(),
            // a whole list from a policy: the settings file has a line per pattern, see `load`
            policy::SKIP_PATTERNS => self.skip_patterns = policy::items(k, v),
            "rleft" => self.ribbon_left = list().collect(),
            "rright" => self.ribbon_right = list().collect(),
            "rhide" => self.ribbon_hidden = list().collect(),
            "ribbon_colours" => self.ribbon_colours = on,
            "folder_icons" => self.named_folders = on,
            "system_places" => self.system_places = on,
            "file_icons" => self.file_icons = if policy::FILE_ICONS.contains(&v) { v.to_string() } else { policy::FILE_ICONS[0].into() },
            "folder_pack" => self.folder_pack = if policy::GAPS.contains(&v) { v.to_string() } else { policy::GAPS[0].into() },
            "icon_gaps" => self.icon_gaps = if policy::GAPS.contains(&v) { v.to_string() } else { policy::GAPS[0].into() },
            "badges" => self.badges = if policy::BADGES.contains(&v) { v.to_string() } else { policy::BADGES[0].into() },
            "app_icon" => self.app_icon = if LOGOS.iter().any(|(l, _)| *l == v) { v.to_string() } else { LOGOS[0].0.into() },
            "iconpack" => self.icon_pack = if v == "system" && prefers_bundled_icons() { "flat".to_string() } else { v.to_string() },
            "animations" if crate::motion::CHOICES.contains(&v) => self.animations = v.to_string(),
            "window_clear" => self.window_clear = v.trim().parse().unwrap_or(0).min(100),
            "window_frost" => self.window_frost = on,
            "menu_clear" => self.menu_clear = v.trim().parse().unwrap_or(0).min(100),
            "menu_match" => self.menu_match = on,
            "menu_blur" => self.menu_blur = v.trim().parse().unwrap_or(60).min(100),
            "zoom_details" => self.zoom_details = zoom_from(v),
            "zoom_icons" => self.zoom_icons = zoom_from(v),
            "density" => self.density = v.parse().unwrap_or(1),
            "title_custom" => self.title_custom = on,
            "window_buttons" => self.window_buttons = if policy::BUTTONS.contains(&v) { v.to_string() } else { policy::BUTTONS[0].into() },
            "title_logo" => self.title_logo = on,
            "title_name2" => self.title_name = on,
            "title_gear" => self.title_gear = on,
            "title_downloads" => self.title_downloads = on,
            "factory_reset" => self.factory_reset = on,
            "title_brand_settings" => self.title_brand_settings = on,
            "new_tab" => self.new_tab = if v.trim().is_empty() { "thispc".into() } else { v.trim().to_string() },
            "restore_tabs2" => self.restore_tabs = on,
            "no_tabs" => self.no_tabs = on,
            "two_panes" => self.two_panes = on,
            "open_archives" => self.open_archives = on,
            "auto_update" => self.auto_update = on,
            "exp_folders" => self.exp_folders = on,
            "exp_win_e" => self.exp_win_e = on,
            "exp_win_e_hook" => self.exp_win_e_hook = on,
            "exp_select" => self.exp_select = on,
            "exp_single" => self.exp_single = on,
            "exp_dialogs" => self.exp_dialogs = on,
            "exp_jump" => self.exp_jump = on,
            "exp_dialog_log" => self.exp_dialog_log = on,
            "exp_ready" => self.exp_ready = on,
            "exp_exclude" => self.exp_exclude = v.to_string(),
            _ => return false,
        }
        true
    }

    /// The simple values as the settings file writes them.
    fn value_lines(&self) -> Vec<(&'static str, String)> {
        let b = |x: bool| (x as u8).to_string();
        let mut off: Vec<&str> = self.ribbon_hidden.iter().map(|s| s.as_str()).collect();
        off.sort();
        let mut lines = vec![
            ("hidden", b(self.show_hidden)),
            ("hide_dots", b(self.hide_dotfiles)),
            ("look", policy::LOOKS[usize::from(!self.explorer)].into()),
            ("background", self.background.clone()),
            ("explorer_mica_bar", b(self.explorer_mica_bar)),
            ("open_new_drives", b(self.open_new_drives)),
            ("start_new_window", b(self.start_new_window)),
            ("intro", b(self.intro)),
            ("share_marks", b(self.share_marks)),
            ("history", b(self.history)),
            ("history_days", self.history_days.to_string()),
            ("recents", b(self.recents)),
            ("downloads_folder", self.downloads_folder.clone()),
            ("downloads_by_type", b(self.downloads_by_type)),
            ("downloads_at_once", self.downloads_at_once.to_string()),
            ("downloads_connections", self.downloads_connections.to_string()),
            ("downloads_limit", self.downloads_limit.to_string()),
            ("torrents_share", self.torrents_share.clone()),
            ("torrents_limit", self.torrents_limit.to_string()),
            ("torrents_upnp", b(self.torrents_upnp)),
            ("torrents_links", b(self.torrents_links)),
            ("browser_downloads", b(self.browser_downloads)),
            ("download_window", self.download_window.clone()),
            ("check_downloads", b(self.check_downloads)),
            ("sandbox_network", b(self.sandbox_network)),
            ("git", b(self.git)),
            ("git_marks", b(self.git_marks)),
            ("git_branch", b(self.git_branch)),
            ("git_hide_ignored", b(self.git_hide_ignored)),
            ("git_network", b(self.git_network)),
            ("git_col_message", b(self.git_col_message)),
            ("git_col_author", b(self.git_col_author)),
            ("git_col_date", b(self.git_col_date)),
            ("git_projects", self.git_projects.clone()),
            ("git_sorted", b(self.git_sorted)),
            ("git_open", b(self.git_open)),
            ("git_fetch", b(self.git_fetch)),
            ("git_stay", b(self.git_stay)),
            ("git_servers", git_ui::servers_text(&self.git_servers)),
            ("transfer_window", self.transfer_window.clone()),
            ("transfer_bar", b(self.transfer_bar)),
            ("activity", b(self.activity)),
            ("sort_key", self.sort_key.word().to_string()),
            ("sort_asc", b(self.sort_asc)),
            ("dirs_first", b(self.dirs_first)),
            ("downloads_newest", b(self.downloads_newest)),
            ("preview", b(self.show_preview)),
            ("ext", b(self.show_ext)),
            ("view", if self.view == View::Icons { "icons".to_string() } else { "details".to_string() }),
            ("theme", self.theme.to_string()),
            ("language", self.language.clone()),
            ("accent2", self.accent.to_string()),
            ("iconpack", self.icon_pack.clone()),
            ("folder_icons", b(self.named_folders)),
            ("folder_pack", self.folder_pack.clone()),
            ("system_places", b(self.system_places)),
            ("file_icons", self.file_icons.clone()),
            ("badges", self.badges.clone()),
            ("icon_gaps", self.icon_gaps.clone()),
            ("app_icon", self.app_icon.clone()),
            ("density", self.density.to_string()),
            ("animations", self.animations.clone()),
            ("window_clear", self.window_clear.to_string()),
            ("window_frost", b(self.window_frost)),
            ("menu_clear", self.menu_clear.to_string()),
            ("menu_match", b(self.menu_match)),
            ("menu_blur", self.menu_blur.to_string()),
            ("zoom_details", self.zoom_details.to_string()),
            ("zoom_icons", self.zoom_icons.to_string()),
            ("title_custom", b(self.title_custom)),
            ("window_buttons", self.window_buttons.clone()),
            ("title_logo", b(self.title_logo)),
            ("title_name2", b(self.title_name)),
            ("title_gear", b(self.title_gear)),
            ("title_downloads", b(self.title_downloads)),
            ("factory_reset", b(self.factory_reset)),
            ("title_brand_settings", b(self.title_brand_settings)),
            ("new_tab", self.new_tab.clone()),
            ("restore_tabs2", b(self.restore_tabs)),
            ("no_tabs", b(self.no_tabs)),
            ("two_panes", b(self.two_panes)),
            ("open_archives", b(self.open_archives)),
            ("auto_update", b(self.auto_update)),
            ("native_props", b(self.native_props)),
            ("folder_sizes", b(self.folder_sizes)),
            ("folder_sizes_network", b(self.folder_sizes_network)),
            ("nested_search", b(self.nested_search)),
            ("nested_search_network", b(self.nested_search_network)),
            ("regex_search", b(self.regex_search)),
            ("search_inside", b(self.search_inside)),
            ("search_hide_sub", b(self.search_hide_sub)),
            ("search_hide_regex", b(self.search_hide_regex)),
            ("search_hide_inside", b(self.search_hide_inside)),
            ("search_hide_help", b(self.search_hide_help)),
            ("rleft", self.ribbon_left.join("|")),
            ("rright", self.ribbon_right.join("|")),
            ("rhide", off.join("|")),
            ("ribbon_colours", b(self.ribbon_colours)),
            ("exp_folders", b(self.exp_folders)),
            ("exp_win_e", b(self.exp_win_e)),
            ("exp_win_e_hook", b(self.exp_win_e_hook)),
            ("exp_select", b(self.exp_select)),
            ("exp_single", b(self.exp_single)),
            ("exp_dialogs", b(self.exp_dialogs)),
            ("exp_jump", b(self.exp_jump)),
            ("exp_dialog_log", b(self.exp_dialog_log)),
            ("exp_ready", b(self.exp_ready)),
            ("exp_exclude", self.exp_exclude.clone()),
            ("search_skip_hidden", b(self.skip_hidden)),
            ("search_skip_system", b(self.skip_system)),
            (policy::SKIP_FOLDERS, self.skip_folders.join("|")),
            (policy::SKIP_NAMES, self.skip_names.join("|")),
            (policy::SKIP_TYPES, self.skip_types.join("|")),
        ];
        lines.extend(search::SKIP_GROUPS.iter().enumerate().map(|(i, g)| (g.0, search::group_value(i, &self.skip_groups[i]))));
        lines
    }

    /// What search never finds: the person's own rules, with what the administrator adds to the lists.
    fn search_skip(&self, pol: &policy::Policy) -> search::Skip {
        let with_fixed = |own: &[String], key: &str| own.iter().cloned().chain(pol.fixed_items(key)).collect::<Vec<_>>();
        search::Skip::new(
            &self.skip_groups,
            self.skip_hidden,
            self.skip_system,
            &with_fixed(&self.skip_folders, policy::SKIP_FOLDERS),
            &with_fixed(&self.skip_names, policy::SKIP_NAMES),
            &with_fixed(&self.skip_types, policy::SKIP_TYPES),
            &with_fixed(&self.skip_patterns, policy::SKIP_PATTERNS),
        )
    }

    /// What a value is when the person never chose one: built in, or the policy default.
    fn baseline() -> Settings {
        let mut s = Settings::defaults();
        for (k, v) in &policy::current().recommended {
            s.set_value(k, v);
        }
        s.fix_ribbon();
        s
    }

    /// Put every fixed policy value back. Runs each frame, so nothing can change one for long.
    fn enforce(&mut self, pol: &policy::Policy) {
        if !pol.any_fixed() {
            return;
        }
        for (k, v) in &pol.fixed {
            // a list the administrator adds to stays the person's own: see `search_skip`
            if !policy::adds_to_own(k) {
                self.set_value(k, v);
            }
        }
        if pol.lock_ribbon {
            let b = Settings::baseline();
            if !pol.has_fixed("rleft") {
                self.ribbon_left = b.ribbon_left;
            }
            if !pol.has_fixed("rright") {
                self.ribbon_right = b.ribbon_right;
            }
            if !pol.has_fixed("rhide") {
                self.ribbon_hidden = b.ribbon_hidden;
            }
        }
        if pol.ribbon_locked() || pol.has_fixed(policy::COMMANDS) || pol.no_custom_commands {
            self.fix_ribbon();
        }
        if let Some(v) = pol.fixed_value(policy::SIDEBAR_PINS) {
            self.set_pins(v);
        }
    }

    /// These settings under another policy, which `take` puts in force. What the one before fixed is the person's again,
    /// and what the next one fixes waits in `kept`.
    fn under_next(&self, take: impl FnOnce()) -> Settings {
        let text = self.text(&self.tabs);
        take();
        Self::load_from(Some(text))
    }

    /// The settings file's form, written as `version=` under its first line. A file without one is version 0, whose
    /// old lines (`explorer_look`, `pin`) `load` turns into today's, and before 4 the look was in several, see `one_look`. A new form adds one here and its step in `load`.
    /// A file from a newer Daleris is read as far as this one understands it, and saving it drops the rest.
    const VERSION: u32 = 4;

    fn load() -> Settings {
        // what's still on its way to the disk is newer than what's there
        let unsaved = UNSAVED.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
        Self::load_from(unsaved.filter(|u| u.tabs.is_none()).map(|u| u.text).or_else(|| Self::file().and_then(|f| crate::util::read_safely(&f))))
    }

    /// The text of a settings file from before version 4. The look was in settings of its own for the colours and the
    /// lines then, Explorer's colours overruled theme and accent on Windows, and being able to see through the window
    /// overruled Mica. Here each becomes the one choice there is now, so everything looks as it did.
    fn one_look(text: &str, version: u32, windows: bool) -> String {
        let last = |key: &str| text.lines().rev().find_map(|l| l.strip_prefix(key)?.strip_prefix('=')).map(str::trim);
        let on = |key: &str| last(key).map(|v| v == "1");
        let (colours, lines, mica) = (on("explorer_colours"), on("explorer_lines"), on("explorer_mica"));
        // version 0: "Look like Windows Explorer" stood in for all of it, with choices of the person's own underneath
        let whole = on("explorer_look").filter(|_| version == 0 && colours.is_none());
        let clear = last("window_clear").map(|v| v.parse().unwrap_or(0) > 0);
        let (had_colours, had_lines) = (colours.or(whole).unwrap_or(windows), lines.or(whole).unwrap_or(windows));
        let mut gone = vec!["explorer_look", "explorer_colours", "explorer_lines", "explorer_mica"];
        let mut new = String::new();
        if whole == Some(true) {
            for (k, v) in [("theme", "0"), ("accent2", "7"), ("explorer_mica_bar", "1"), ("iconpack", "system"), ("density", "0"), ("search_hide_sub", "1"), ("search_hide_regex", "1"), ("search_hide_help", "1")] {
                gone.push(k);
                new += &format!("{k}={v}\n");
            }
        } else if windows && had_colours {
            gone.extend(["theme", "accent2"]);
        }
        if colours.or(lines).or(whole).is_some() {
            new += &format!("look={}\n", policy::LOOKS[usize::from(!had_colours && !had_lines)]);
        }
        if clear.or(mica).or(whole).is_some() {
            let mica = windows && whole != Some(false) && mica.unwrap_or(true);
            new += &format!("background={}\n", if clear == Some(true) { "clear" } else if mica { "mica" } else { "solid" });
        }
        if clear == Some(false) {
            gone.push("window_clear");
        }
        text.lines().filter(|l| !l.split_once('=').is_some_and(|(k, _)| gone.contains(&k))).flat_map(|l| [l, "\n"]).chain([new.as_str()]).collect()
    }

    /// The settings from the text of a settings file, or for the first run.
    fn load_from(saved: Option<String>) -> Settings {
        let pol = policy::current();
        let mut s = Settings::baseline();
        let mut sections: Vec<SectionCfg> = Vec::new();
        let mut legacy_pins: Vec<PathBuf> = Vec::new();
        let mut spins: Vec<(String, PathBuf)> = Vec::new();
        let first_run = saved.is_none();
        (s.intro_seen, s.fresh) = (!first_run, first_run);
        let version: u32 = saved.as_deref().and_then(|t| t.lines().find_map(|l| l.strip_prefix("version="))).and_then(|v| v.trim().parse().ok()).unwrap_or(0);
        let mut own_patterns = false;
        if let Some(text) = saved.map(|t| if version < 4 { Self::one_look(&t, version, cfg!(windows)) } else { t }) {
            for line in text.lines() {
                let Some((k, v)) = line.split_once('=') else { continue };
                // written by `esc`, see `put`
                let (k, escaped) = k.strip_suffix('%').map_or((k, None), |k| (k, Some(v)));
                let plain = escaped.map(|v| unesc(v).to_string_lossy().into_owned());
                let v = plain.as_deref().unwrap_or(v);
                // a line per pattern; the first one replaces the default list, and an empty one stands for an empty list
                if k == policy::SKIP_PATTERNS {
                    if !own_patterns {
                        s.skip_patterns.clear();
                        own_patterns = true;
                    }
                    if !v.trim().is_empty() {
                        s.skip_patterns.push(v.to_string());
                    }
                    continue;
                }
                // the person's own choice waits underneath a fixed policy
                if pol.is_fixed(k) {
                    s.kept.push(line.to_string());
                    continue;
                }
                if s.set_value(k, v) {
                    continue;
                }
                match k {
                    "colw" => {
                        for part in v.split(';') {
                            if let Some((id, w)) = part.split_once(':') {
                                if let Ok(w) = w.parse::<f32>() {
                                    s.col_w.insert(id.to_string(), w.clamp(30.0, 3000.0));
                                }
                            }
                        }
                    }
                    "intro_seen" => s.intro_seen = v == "1",
                    "preview_w" => s.preview_w = v.parse::<f32>().ok().filter(|w| w.is_finite()).map(|w| w.clamp(PREVIEW_LEAST, 3000.0)),
                    "ffirst" => {
                        if let Some((folder, on)) = v.rsplit_once('\t') {
                            s.folder_firsts.insert(folder.to_string(), on == "1");
                        }
                    }
                    "gittrust" => {
                        if let Some((top, what)) = v.split_once('\t') {
                            s.git_trusted.insert(top.to_string(), what.to_string());
                        }
                    }
                    "fsort" => {
                        // the folder's name can hold a tab too, and the sort is the last three parts
                        if let Some((folder, spec)) = v.rmatch_indices('\t').nth(2).map(|(i, _)| (&v[..i], &v[i + 1..])) {
                            if let Some(spec) = SortSpec::decode(spec) {
                                s.folder_sorts.insert(folder.to_string(), spec);
                            }
                        }
                    }
                    "search" => s.searches.extend(crate::saved_search::SavedSearch::read(v).filter(|n| !s.searches.iter().any(|o| o.id == n.id))),
                    "pin" => legacy_pins.push(PathBuf::from(v)),
                    "section" => {
                        let f: Vec<&str> = v.splitn(4, '\t').collect();
                        if f.len() == 4 {
                            sections.push(SectionCfg { id: f[0].into(), visible: f[1] == "1", collapsed: f[2] == "1", title: f[3].into(), pins: Vec::new() });
                        }
                    }
                    "spin" => {
                        if let Some((id, p)) = v.split_once('\t') {
                            let p = escaped.and_then(|e| e.split_once("%09")).map_or_else(|| PathBuf::from(p), |(_, p)| unesc(p));
                            spins.push((id.into(), p));
                        }
                    }
                    "shide" => {
                        s.side_hidden.insert(v.to_string());
                    }
                    "sorder" => {
                        if let Some((id, keys)) = v.split_once('\t') {
                            s.side_order.insert(id.into(), keys.split('|').filter(|k| !k.is_empty()).map(String::from).collect());
                        }
                    }
                    "morder" => s.menu_order = menu_layout::read_keys(v),
                    // a line per group, and an empty one for none at all
                    "mgroup" => {
                        let groups = s.menu_groups.get_or_insert_default();
                        groups.extend(menu_layout::MenuGroup::read(v).filter(|n| !groups.iter().any(|g| g.key == n.key)));
                    }
                    "micon" => {
                        if let Some((key, icon)) = v.split_once('\t').and_then(|(k, i)| Some((menu_layout::read_keys(k).pop()?, i))) {
                            s.menu_icons.insert(key, icon.trim().to_string());
                        }
                    }
                    "shortcut" => s.shortcuts.extend(shortcuts::read_line(v)),
                    "server" => s.servers.extend(crate::remote::Place::read(v)),
                    "tab" => s.tabs.push(escaped.map_or_else(|| PathBuf::from(v), unesc)),
                    "menu" => {
                        let mut it = v.splitn(3, '\t');
                        if let (Some(m), Some(key)) = (it.next().and_then(MenuMode::from_word), it.next()) {
                            s.menu_rules.insert(key.to_string(), (m, it.next().unwrap_or(key).to_string()));
                        }
                    }
                    "cmd" => {
                        let mut it = v.splitn(3, '\t');
                        if let (Some(applies), Some(label), Some(command)) = (it.next(), it.next(), it.next()) {
                            s.custom.push(CustomCmd { label: label.into(), command: command.into(), applies: applies.into() });
                        }
                    }
                    _ => {}
                }
            }
        }
        if !sections.is_empty() {
            for d in default_sections() {
                if !sections.iter().any(|x| x.id == d.id) {
                    sections.push(d);
                }
            }
            s.sections = sections;
        } else {
            // the first run: sections the administrator hides by default
            for sec in &mut s.sections {
                sec.visible = !pol.section_hidden_by_default(&sec.id);
            }
        }
        for (id, p) in spins {
            if let Some(sec) = s.section_mut(&id) {
                sec.pins.push(p);
            }
        }
        // version 0: pins were all Quick access's
        if let Some(q) = s.section_mut("quick").filter(|_| version == 0) {
            q.pins.extend(legacy_pins);
        }
        // the first run: what the administrator suggests for the sidebar and the person's own commands
        if first_run {
            if let Some(v) = pol.recommended_value(policy::SIDEBAR_PINS) {
                s.set_pins(v);
            }
            if let Some(v) = pol.recommended_value(policy::SIDEBAR_ORDER) {
                s.order_sections(v);
            }
            if let Some(v) = pol.recommended_value(policy::COMMANDS) {
                s.custom = policy::commands(v).into_iter().map(|(label, applies, command)| CustomCmd { label, command, applies }).collect();
            }
        }
        if version < 2 && !pol.has_fixed("rright") {
            s.preview_to_the_edge();
        }
        // their button has gone from here to the title bar
        if version < 3 && !pol.has_fixed("rright") && !pol.has_fixed("rleft") {
            s.ribbon_right.retain(|id| id != "downloads");
            s.ribbon_left.retain(|id| id != "downloads");
        }
        s.fix_ribbon();
        // the branch was in the bottom bar, with a switch of its own: who had it off doesn't get its button either
        if !s.git_branch && !pol.has_fixed("git_branch") {
            s.git_branch = true;
            s.ribbon_hidden.insert("git".into());
        }
        s.enforce(&pol);
        crate::remote::learn(&s.servers);
        s
    }
    fn save(&self, tabs: &[PathBuf]) {
        let _ = Self::write(&self.text(tabs));
    }

    /// Saves without waiting for the disk. The window does this after everything a person does in it, and a disk that's
    /// busy with a big copy can take seconds to say a file is safely written. `only_tabs`: nothing else changed.
    fn save_soon(&self, tabs: &[PathBuf], only_tabs: bool, ctx: &egui::Context) {
        let lock = || UNSAVED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut new = Unsaved { text: self.text(tabs), tabs: only_tabs.then(|| tab_lines(tabs)) };
        {
            let mut waits = lock();
            // a change that isn't written yet still has to be
            if waits.as_ref().is_some_and(|w| w.tabs.is_none()) {
                new.tabs = None;
            }
            // one that's being written already is followed by this one
            if waits.replace(new).is_some() {
                return;
            }
        }
        let ctx = ctx.clone();
        let started = bg::spawn("settings", move || {
            loop {
                let Some(new) = lock().clone() else { return };
                new.write();
                let mut newest = lock();
                if newest.as_ref() == Some(&new) {
                    *newest = None;
                    break;
                }
            }
            if NOT_SAVED.lock().is_ok_and(|e| e.is_some()) {
                ctx.request_repaint();
            }
        });
        if !started {
            let new = lock().take();
            new.inspect(Unsaved::write);
        }
    }

    /// Waits until `save_soon` is done, for the end of the program.
    fn saved() {
        while UNSAVED.lock().unwrap_or_else(std::sync::PoisonError::into_inner).is_some() {
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn text(&self, tabs: &[PathBuf]) -> String {
        let mut out = format!("{SETTINGS_HEADER}version={}\n", Self::VERSION);
        out += &self.body();
        out += &tab_lines(tabs);
        out
    }

    fn write(text: &str) -> std::io::Result<()> {
        let Some(f) = Self::file() else { return Ok(()) };
        std::fs::create_dir_all(f.parent().unwrap()).and_then(|()| write_safely(&f, text)).inspect_err(|e| log::warn!("couldn't save the settings: {e}"))
    }

    /// Everything but the tab list, always in the same order, so two copies can be compared.
    fn body(&self) -> String {
        let b = |x: bool| x as u8;
        let pol = policy::current();
        let mut out = String::new();
        // only what the person chose, so a new default from the administrator still reaches them
        let baseline = Settings::baseline();
        let base = baseline.value_lines();
        for ((k, v), (_, d)) in self.value_lines().iter().zip(base.iter()) {
            if v != d && !pol.is_fixed(k) {
                put(&mut out, k, v);
            }
        }
        if self.skip_patterns != baseline.skip_patterns {
            if self.skip_patterns.is_empty() {
                put(&mut out, policy::SKIP_PATTERNS, "");
            }
            for p in &self.skip_patterns {
                put(&mut out, policy::SKIP_PATTERNS, p);
            }
        }
        for line in &self.kept {
            out += &format!("{line}\n");
        }
        for sec in &self.sections {
            put(&mut out, "section", format!("{}\t{}\t{}\t{}", sec.id, b(sec.visible), b(sec.collapsed), sec.title.replace('\t', " ")));
            // pins a policy fixes aren't the person's: theirs wait in `kept`
            if !pol.is_fixed("spin") {
                for p in &sec.pins {
                    let mut line = std::ffi::OsString::from(format!("{}\t", sec.id));
                    line.push(p);
                    put(&mut out, "spin", line);
                }
            }
        }
        for s in &self.searches {
            put(&mut out, "search", s.line());
        }
        for p in &self.servers {
            put(&mut out, "server", p.line());
        }
        for (folder, spec) in &self.folder_sorts {
            put(&mut out, "fsort", format!("{folder}\t{}", spec.encode()));
        }
        for (folder, on) in &self.folder_firsts {
            put(&mut out, "ffirst", format!("{folder}\t{}", b(*on)));
        }
        for (top, what) in &self.git_trusted {
            put(&mut out, "gittrust", format!("{top}\t{what}"));
        }
        let mut hidden: Vec<&String> = self.side_hidden.iter().collect();
        hidden.sort();
        for k in hidden {
            put(&mut out, "shide", k);
        }
        let mut orders: Vec<_> = self.side_order.iter().collect();
        orders.sort_by_key(|(id, _)| id.as_str());
        for (id, keys) in orders {
            put(&mut out, "sorder", format!("{id}\t{}", keys.join("|")));
        }
        if !self.col_w.is_empty() {
            let mut widths: Vec<_> = self.col_w.iter().collect();
            widths.sort_by_key(|(k, _)| k.as_str());
            out += &format!("colw={}\n", widths.iter().map(|(k, w)| format!("{k}:{w:.0}")).collect::<Vec<_>>().join(";"));
        }
        if !self.intro_seen {
            out += "intro_seen=0\n";
        }
        if let Some(w) = self.preview_w {
            put(&mut out, "preview_w", format!("{w:.0}"));
        }
        if !self.menu_order.is_empty() {
            put(&mut out, "morder", menu_layout::write_keys(&self.menu_order));
        }
        if let Some(groups) = &self.menu_groups {
            if groups.is_empty() {
                out += "mgroup=\n";
            }
            for g in groups {
                put(&mut out, "mgroup", g.line());
            }
        }
        for (key, icon) in &self.menu_icons {
            put(&mut out, "micon", format!("{}\t{}", menu_layout::write_keys(std::slice::from_ref(key)), icon.replace(['\n', '\r', '\t'], " ")));
        }
        out += &self.shortcut_lines();
        let mut rules: Vec<_> = self.menu_rules.iter().collect();
        rules.sort_by_key(|(key, _)| key.as_str());
        for (key, (mode, label)) in rules {
            put(&mut out, "menu", format!("{}\t{key}\t{label}", mode.word()));
        }
        for c in &self.custom {
            put(&mut out, "cmd", format!("{}\t{}\t{}", c.applies, c.label.replace('\t', " "), c.command.replace('\t', " ")));
        }
        out
    }
}

pub struct App {
    /// Daleris's own look: where the tab in front is drawn, the list of the pane in front when there are two, the list's
    /// place in the last frame, and how much wider it's going to be
    front_tab: Option<(Rect, f32)>,
    front_pane: Option<Rect>,
    list_area: Rect,
    list_settles: f32,
    preview_w: f32,
    /// where the picture of the item the cursor is on was drawn, and in which pass
    cursor_pic: Option<(u64, Rect)>,
    /// what quick look showed last, and its way back once it's gone
    look_shown: Option<quick_look::Shown>,
    look_leaves: Option<quick_look::Shown>,
    tabs: Vec<Tab>,
    active: usize,
    next_id: u64,
    /// tabs closed in this window, the last one at the end, to open again
    closed: Vec<ClosedTab>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    ctx: egui::Context,
    places: Vec<Place>,
    clouds: Vec<CloudRoot>,
    drives: Vec<Drive>,
    settings: Settings,
    /// the settings as this window last read or wrote them (several windows share one file)
    saved_body: std::cell::RefCell<String>,
    was_focused: bool,
    loader: Loader,
    icons: HashMap<String, Slot>,
    /// Windows icons that failed to load: when last tried and how often, to be asked for again a few times.
    icon_retry: HashMap<String, (f64, u8)>,
    /// Windows icons asked for and not back yet: when last asked and how often. A call can hang for good.
    icon_asked: HashMap<String, (f64, u8)>,
    /// the language text was last shown in, once it has been set
    language_shown: Option<crate::i18n::Lang>,
    type_names: HashMap<String, String>,
    thumb_order: VecDeque<String>,
    /// of those, the ones that fill their rectangle, as a photo does and an icon doesn't
    solid_thumbs: HashSet<String>,
    indexes: Vec<Arc<Index>>,
    /// the status bar's "Search them this time" was clicked
    net_deep_asked: bool,
    /// files were dragged out of the window and Windows had the mouse: egui never saw the button go up
    drag_left_window: bool,
    preview: Preview,
    toast: Option<(String, Instant, bool)>,
    /// The folder dragged files are over this frame, for the label under the pointer.
    drop_hint: Option<PathBuf>,
    /// the sidebar section dragged folders would be pinned to
    pin_hint: Option<String>,
    /// A tab dragged files have been held over since then: it opens after a moment, so they can go into its folders.
    drag_tab_hover: Option<(usize, Instant)>,
    focus_search: bool,
    editing_address: Option<String>,
    focus_address: bool,
    recents: recents::Recents,
    /// the search in front is being given a name
    naming: Option<saved_searches::Naming>,
    /// a saved search this window was started for, until it knows the drives
    first_search: Option<String>,
    shot: Option<Shot>,
    updater: Option<crate::update::Updater>,
    auto_update_on: Arc<AtomicBool>,
    /// the version whose notice the person answered with Later
    update_notice_closed: Option<String>,
    /// The title the window has, as sending one also asks for another frame.
    window_title: String,
    #[cfg_attr(not(windows), allow(dead_code))]
    /// waiting out of sight for Win + E, see `ready.rs`
    #[cfg(windows)]
    ready: Option<crate::ready::Ready>,
    /// since when the window has had the focus, so the click that gave it doesn't count as one on an item
    focused_since: Option<Instant>,
    acts: Vec<Act>,
    /// one's own commands on the ribbon bar, as they look now
    bar_commands: Vec<menu::MEntry>,
    started: Instant,
    /// the Windows menu behind the right-click menu that's open now
    shell_menu: Option<shell::ShellMenu>,
    /// what Windows added to menus before, and the kind of the open one
    menu_memory: menu_memory::MenuMemory,
    menu_kind: String,
    /// when Windows was last asked what its New menu has
    new_asked: Option<Instant>,
    /// the menu and the key of an item chosen in it before Windows could be asked for it
    shell_waits: Option<(u64, String)>,
    /// a right-click menu that opens as soon as Windows has said what goes into it
    popup_wanted: Option<menu::PopupWanted>,
    /// where Windows's own menu opens: in the place of the menu or below the button it was asked for in
    classic_at: Option<egui::Pos2>,
    /// when a click beside the menu closed it
    popup_shut: f64,
    /// asks whether to reset the settings
    reset_asked: bool,
    /// while it has the window
    intro: Option<intro::Intro>,
    /// for the next frame
    intro_asked: bool,
    /// the keys that count, as the settings and policies have them this frame
    keys: shortcuts::Keys,
    /// Settings waits for new keys for a command
    recording: Option<shortcuts::Recording>,
    /// the clipboard was asked for with keys other than the system's own
    #[cfg(not(windows))]
    paste_asked: bool,
    /// the tab whose columns are to be as wide as what's in them
    fit_columns: Option<u64>,
    /// below the name of the item the arrow keys are on, and when that was drawn
    cursor_at: Option<(u64, egui::Pos2)>,
    shell_tex: HashMap<u32, TextureHandle>,
    /// Windows/app menu items seen this session (key, label), for the customiser
    seen_shell: std::collections::BTreeMap<String, String>,
    customizer: menu::Customizer,
    own_icons: own_icons::OwnIcons,
    /// what's being dragged in the editors in Settings
    arrange: arrange::Dragging,
    settings_page: settings_page::Page,
    history: history_page::HistoryView,
    /// the browsers, whether each is here and connected, and when that was looked at
    browsers: (Vec<(&'static str, bool, bool)>, Option<Instant>),
    /// Windows was told to switch its sandbox on
    sandbox_asked: bool,
    downloads: downloads_page::DownloadsView,
    git: git_ui::GitView,
    duplicates: duplicates_page::DuplicatesView,
    activity: activity::Activity,
    /// the file transfers of every window, see `transfers::follow_board`
    board: Arc<std::sync::Mutex<Vec<transfers::Running>>>,
    /// when the files were last zoomed, for the slider that comes up then
    zoomed_at: Option<Instant>,
    /// how far Ctrl and the wheel have come towards the next zoom step
    zoom_way: f32,
    /// someone asked for a check for updates: 1 until it's under way, 2 until there's an answer
    update_asked: u8,
    /// every setting there is, while the search box looks for one
    settings_index: Vec<settings_page::Hit>,
    /// sidebar section being renamed inline: (section id, text)
    renaming_section: Option<(String, String)>,
    /// what's being typed into the four "Never found in search" lists
    skip_new: [String; 4],
    maximized: bool,
    props: Option<props::PropsState>,
    /// folder sizes, counted in the background
    sizer: crate::dirsize::DirSizer,
    /// last time the list re-sorted because folder sizes came in
    size_resort: Instant,
    popup: Option<menu::Popup>,
    popup_serial: u64,
    /// last time Windows' theme/accent was checked (for 'follow Windows')
    /// the folder that's looked at for open files: its tab, whether that's shared, and where it is
    looks_for: Option<(u64, bool, PathBuf)>,
    /// a look at the drive list is under way
    drives_busy: Arc<AtomicBool>,
    /// the logo the window has as its icon, by its place in `LOGOS`
    icon_shown: Option<usize>,
    /// drives being ejected right now
    ejecting: Vec<char>,
    /// a look asked for while one was under way, to run as soon as that one is done (`true`: all drives)
    drives_again: Option<bool>,
    /// network drives that haven't said how they are yet, since when
    drive_wait: HashMap<char, Instant>,
    /// what dropping into a folder would run into, checked once per drag
    drop_checks: HashMap<PathBuf, Arc<std::sync::OnceLock<Result<(), fsx::NoWrite>>>>,
    drive_poll: Instant,
    /// the preview that's wanted now, so that ones nobody wants any more don't run
    preview_wanted: Arc<std::sync::atomic::AtomicU64>,
    /// the 'Connect to server' dialog (Linux/macOS): url, user, password
    /// copies, moves and deletes that are running, see `ops`
    transfers: transfers::Transfers,
    /// what Ctrl+Z takes back, the last one first
    did: Vec<ops::Did>,
    /// what's about to be deleted for good, once the person says so
    confirm_delete: Option<ops::Erase>,
    rename_many: Option<rename_many::RenameMany>,
    compressing: Option<compress::Compressing>,
    password_asked: Option<archives::PasswordAsked>,
    quick_look: Option<quick_look::QuickLook>,
    /// how loud films and music play there, from 0 to 1, and less than 0 while muted
    volume: f64,
    panes: Option<panes::Panes>,
    shelf: shelf::Shelf,
    /// which one is still wanted, for those that wait to be read
    quick_look_wanted: Arc<std::sync::atomic::AtomicU64>,
    /// deletes on a share whose server keeps the files, by their job's number
    kept_by_server: Vec<(u64, crate::recycle::Server, Vec<PathBuf>)>,
    /// the pictures other people's notes carry, by who
    faces: HashMap<String, Arc<crate::presence::Face>>,
    /// the window's own handle, once known (Windows)
    #[cfg_attr(not(windows), allow(dead_code))]
    hwnd: isize,
    /// what the system was told about the window: that one can see through it, and to blur what's behind
    #[cfg(not(windows))]
    behind: Option<(bool, bool)>,
    /// the tab being dragged, by its place in the strip
    tab_drag: Option<usize>,
    /// tabs other Daleris windows hand to this one (Windows)
    #[cfg(windows)]
    tab_requests: Option<Receiver<daleris_integration::pipe::Request>>,
    servers: servers::Servers,
    /// this process is an app's Open or Save dialog. See picker.rs.
    picker: Option<Picker>,
    /// the Windows Explorer switches as last applied to the system
    explorer_applied: Option<(Vec<(crate::integration::Feature, bool)>, String)>,
    /// the system is being brought in line with the switches
    explorer_syncing: bool,
    explorer_status_at: Option<Instant>,
    explorer_live: Vec<(crate::integration::Feature, crate::integration::Live)>,
    /// folders new launches send to this window, while it takes them
    #[cfg(windows)]
    requests: Option<Receiver<daleris_integration::pipe::Request>>,
    #[cfg(windows)]
    serving: Arc<AtomicBool>,
    /// what the Ctrl + G watcher was last told this window shows
    jump_told: Option<Option<PathBuf>>,
    /// the row being drawn is selected or pointed at
    in_hand: bool,
    /// endings Windows has only its blank page for
    nobody_knows: HashSet<String>,
    pace: Pace,
}

/// Frame timing for the log: when the first frame came, and, with DALERIS_LOG=debug, how many frames a second
/// scrolling, animations and drags really get.
#[derive(Default)]
struct Pace {
    shown: bool,
    last: Option<Instant>,
    /// the current run of back-to-back frames: when it started, how many so far, the longest gap
    run: Option<(Instant, u32, Duration)>,
    /// time spent building frames in the current run, and the longest one
    work: (Duration, Duration),
    /// frames since then, idle or not, to see that the window rests when nothing changes
    tally: Option<(Instant, u32)>,
}

impl Pace {
    fn frame(&mut self, now: Instant) {
        if !std::mem::replace(&mut self.shown, true) {
            log::info!("first frame {} ms after start", crate::logging::since_start().as_millis());
        }
        let (since, count) = self.tally.get_or_insert((now, 0));
        *count += 1;
        if now - *since >= Duration::from_secs(10) {
            log::debug!("{count} frames in the last {} s", (now - *since).as_secs());
            self.tally = Some((now, 0));
        }
        let gap = self.last.replace(now).map(|l| now - l);
        // more than 100 ms between frames is idle, not a slow frame
        match (gap, &mut self.run) {
            (Some(g), Some((start, n, worst))) if g < Duration::from_millis(100) => {
                *n += 1;
                *worst = (*worst).max(g);
                let span = now - *start;
                if span >= Duration::from_secs(1) {
                    let (sum, most) = std::mem::take(&mut self.work);
                    log::debug!("{:.0} frames a second, longest gap {} ms, building a frame took {:.1} ms on average, at most {:.1} ms", *n as f32 / span.as_secs_f32(), worst.as_millis(), sum.as_secs_f32() * 1000.0 / (*n).max(1) as f32, most.as_secs_f32() * 1000.0);
                    self.run = Some((now, 0, Duration::ZERO));
                }
            }
            _ => {
                self.run = Some((now, 0, Duration::ZERO));
                self.work = Default::default();
            }
        }
    }
}

const PER_FILE_ICON: [&str; 11] = ["exe", "lnk", "ico", "url", "cur", "ani", "scr", "msc", "cpl", "appref-ms", "website"];

/// `daleris --downloads`: the person's settings for it, looked at again as it goes.
pub fn serve_downloads() {
    let theirs = fsx::downloads_folder();
    crate::fetch::serve(move || {
        crate::policy::look_again();
        let s = Settings::load();
        crate::i18n::set(crate::i18n::Lang::from_setting(&s.language));
        crate::history::keep(s.history);
        let folder = if s.downloads_folder.is_empty() { theirs.clone() } else { PathBuf::from(s.downloads_folder) };
        let share = crate::torrent::SHARES.iter().find(|w| w.1 == s.torrents_share).map_or(Default::default(), |w| w.0);
        let torrents = (!policy::current().no_torrents).then_some(crate::torrent::Set { share, up: u64::from(s.torrents_limit) * 1024, upnp: s.torrents_upnp });
        crate::fetch::Rules { folder, by_type: s.downloads_by_type, at_once: s.downloads_at_once as usize, connections: s.downloads_connections as usize, limit: u64::from(s.downloads_limit) * 1024, check: cfg!(windows) && s.check_downloads, torrents }
    });
}

impl App {
    pub fn new(cc: &eframe::CreationContext, mut wanted: Wanted, query: Option<String>, screenshot: Option<PathBuf>, picker: Option<Picker>) -> App {
        log::debug!("window and graphics ready {} ms after start", crate::logging::since_start().as_millis());
        shell::init_com();
        glass::allow(cc.gl.is_some());
        if let Some(gl) = &cc.gl {
            use eframe::glow::{self, HasContext};
            // SAFETY: only reads two strings from the context eframe just made current.
            let (renderer, version) = unsafe { (gl.get_parameter_string(glow::RENDERER), gl.get_parameter_string(glow::VERSION)) };
            log::info!("graphics: {renderer}, OpenGL {version}");
        }
        #[cfg(windows)]
        if let Some(r) = &cc.wgpu_render_state {
            let i = r.adapter.get_info();
            log::info!("graphics: {}, Direct3D 12, driver {}", i.name, i.driver_info);
        }
        install(&cc.egui_ctx);
        let ctx = cc.egui_ctx.clone();
        let (tx, rx) = channel();
        let mut places = fsx::known_folders();
        let mut settings = if screenshot.is_some() && !test_real_settings() { Settings::defaults() } else { Settings::load() };
        if std::env::var("DALERIS_TEST_NATIVE_TITLE").is_ok() {
            settings.title_custom = false;
        }
        policy::watch(cc.egui_ctx.clone());
        watch_colours(cc.egui_ctx.clone());
        bg::spawn("clear-temp", crate::archive::clear_temp);
        if std::env::var("DALERIS_VIEW").as_deref() == Ok("icons") {
            settings.view = View::Icons;
        }
        let home = places.iter().find(|p| p.name == "Home").map(|p| p.path.clone()).unwrap_or_else(|| PathBuf::from("C:\\")); // i18n-ignore: place name compared as a key
        let auto_update_on = Arc::new(AtomicBool::new(settings.auto_update));
        // test runs must never look for updates, nor a window waiting for Win + E until it's shown
        let updater = (screenshot.is_none() && picker.is_none() && !waits_for_win_e()).then(|| crate::update::Updater::start(cc.egui_ctx.clone(), auto_update_on.clone()));
        // test hook: Downloads moved elsewhere, which also keeps other people's files out of test pictures
        if let Some(d) = std::env::var_os("DALERIS_TEST_DOWNLOADS") {
            if let Some(p) = places.iter_mut().find(|p| p.name == "Downloads") { // i18n-ignore: place name compared as a key
                p.path = PathBuf::from(d);
            }
        }
        let _ = KNOWN_PLACES.set(places.iter().map(|p| (p.name.clone(), p.path.clone())).collect());
        // test hook: what a high-DPI screen looks like
        if let Some(z) = std::env::var("DALERIS_TEST_ZOOM").ok().and_then(|z| z.parse().ok()) {
            cc.egui_ctx.set_zoom_factor(z);
        }
        #[cfg(windows)]
        if std::env::var_os("DALERIS_TEST_BACKGROUND").is_some() {
            shell::test_never_activate();
        }
        let mut app = App {
            tabs: Vec::new(),
            active: 0,
            next_id: 1,
            closed: Vec::new(),
            tx,
            rx,
            loader: Loader::new(ctx.clone()),
            ctx,
            places,
            clouds: Vec::new(),
            drives: Vec::new(),
            saved_body: std::cell::RefCell::new(settings.body()),
            was_focused: true,
            settings,
            icons: HashMap::new(),
            icon_retry: HashMap::new(),
            icon_asked: HashMap::new(),
            language_shown: None,
            type_names: HashMap::new(),
            thumb_order: VecDeque::new(),
            solid_thumbs: HashSet::new(),
            indexes: Vec::new(),
            net_deep_asked: false,
            drag_left_window: false,
            preview: Preview { path: None, entry: None, stamp: 0, reading: false, generation: 0, content: PvContent::Nothing, copy: None, picture: None, below: 260.0 },
            toast: None,
            drop_hint: None,
            pin_hint: None,
            drag_tab_hover: None,
            focus_search: false,
            editing_address: None,
            focus_address: false,
            recents: Default::default(),
            naming: None,
            first_search: wanted.search.take(),
            shot: screenshot.map(|path| Shot {
                path,
                frames: 0,
                requested: false,
                more: std::env::var("DALERIS_TEST_SHOT_MORE").unwrap_or_default().split(',').filter_map(|f| f.parse().ok()).collect(),
                saving: None,
                taken: Arc::default(),
            }),
            updater,
            auto_update_on: auto_update_on.clone(),
            update_notice_closed: None,
            window_title: String::new(),
            #[cfg(windows)]
            ready: None,
            focused_since: None,
            acts: Vec::new(),
            bar_commands: Vec::new(),
            started: Instant::now(),
            shell_menu: None,
            menu_memory: Default::default(),
            menu_kind: String::new(),
            shell_waits: None,
            new_asked: None,
            popup_wanted: None,
            classic_at: None,
            popup_shut: 0.0,
            reset_asked: false,
            intro: None,
            intro_asked: false,
            keys: Default::default(),
            recording: None,
            #[cfg(not(windows))]
            paste_asked: false,
            fit_columns: None,
            cursor_at: None,
            shell_tex: HashMap::new(),
            seen_shell: Default::default(),
            customizer: menu::Customizer::default(),
            own_icons: Default::default(),
            arrange: Default::default(),
            settings_page: settings_page::Page::General,
            history: Default::default(),
            browsers: Default::default(),
            sandbox_asked: false,
            downloads: Default::default(),
            git: Default::default(),
            duplicates: Default::default(),
            activity: Default::default(),
            board: Default::default(),
            zoom_way: 0.0,
            zoomed_at: None,
            settings_index: Vec::new(),
            update_asked: 0,
            renaming_section: None,
            skip_new: Default::default(),
            maximized: false,
            props: None,
            sizer: crate::dirsize::DirSizer::new(cc.egui_ctx.clone()),
            size_resort: Instant::now(),
            popup: None,
            popup_serial: 0,
            looks_for: None,
            drives_busy: Arc::new(AtomicBool::new(false)),
            icon_shown: None,
            ejecting: Vec::new(),
            drives_again: None,
            drive_wait: HashMap::new(),
            drop_checks: HashMap::new(),
            drive_poll: Instant::now(),
            front_tab: None,
            front_pane: None,
            list_area: Rect::NOTHING,
            list_settles: 0.0,
            preview_w: 280.0,
            cursor_pic: None,
            look_shown: None,
            look_leaves: None,
            preview_wanted: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            transfers: Default::default(),
            did: Vec::new(),
            confirm_delete: None,
            rename_many: None,
            compressing: None,
            password_asked: None,
            quick_look: None,
            volume: 1.0,
            panes: None,
            shelf: Default::default(),
            quick_look_wanted: Arc::default(),
            kept_by_server: Vec::new(),
            faces: HashMap::new(),
            hwnd: 0,
            #[cfg(not(windows))]
            behind: None,
            tab_drag: None,
            #[cfg(windows)]
            tab_requests: None,
            servers: Default::default(),
            picker,
            explorer_applied: None,
            explorer_syncing: false,
            explorer_status_at: None,
            explorer_live: Vec::new(),
            #[cfg(windows)]
            requests: None,
            #[cfg(windows)]
            serving: Arc::new(AtomicBool::new(false)),
            jump_told: None,
            in_hand: false,
            nobody_knows: HashSet::new(),
            pace: Pace::default(),
        };
        app.follow_language();
        app.apply_theme();
        // those keys are commands like any other, see `shortcuts`
        app.ctx.options_mut(|o| o.zoom_with_keyboard = false);
        app.refresh_drives();
        app.refresh_clouds();
        app.watch_drives();
        app.load_menu_memory();
        #[cfg(windows)]
        {
            app.tab_requests = crate::integration::serve_window_requests(cc.egui_ctx.clone());
        }

        let offers = std::mem::take(&mut wanted.offers);
        app.first_tabs(wanted, home);
        app.take_offers(offers);
        // test hook: DALERIS_TEST_PROPS=<path> opens the Properties window
        if let Ok(p) = std::env::var("DALERIS_TEST_PROPS") {
            if !p.is_empty() {
                app.open_props(vec![PathBuf::from(p)]);
            }
        }
        if app.picker.is_none() {
            transfers::follow_board(app.board.clone(), app.ctx.clone());
            downloads_page::follow(app.tx.clone(), app.ctx.clone());
            app.shelf = shelf::Shelf::begin(app.shot.is_none() || test_real_settings(), app.tx.clone(), app.ctx.clone());
        }
        // test hook: DALERIS_PAGE=general|appearance|icons|files|search|history|downloads|check|git|sidebar|ribbon|menu|shortcuts|explorer|about opens Settings on that page
        if let Ok(p) = std::env::var("DALERIS_PAGE") {
            app.settings_page = match p.as_str() {
                "general" => settings_page::Page::General,
                "icons" => settings_page::Page::Icons,
                "search" => settings_page::Page::Search,
                "history" => settings_page::Page::History,
                "downloads" => settings_page::Page::Downloads,
                "check" => settings_page::Page::Check,
                "git" => settings_page::Page::Git,
                "sidebar" => settings_page::Page::Sidebar,
                "ribbon" => settings_page::Page::Ribbon,
                "menu" => settings_page::Page::ContextMenu,
                "shortcuts" => settings_page::Page::Shortcuts,
                "files" => settings_page::Page::Files,
                "explorer" => settings_page::Page::Explorer,
                "about" => settings_page::Page::About,
                _ => settings_page::Page::Appearance,
            };
            if !p.is_empty() {
                app.open_tab(Loc::Settings, true);
            }
        }
        // `--query text` opens with a search running in the first tab
        if let Some(q) = query.filter(|q| !q.trim().is_empty()) {
            let mut t = std::mem::replace(&mut app.tabs[0], Tab::new(0, Loc::ThisPc));
            t.query = q;
            app.query_changed(&mut t);
            app.tabs[0] = t;
        }
        log::debug!("set up {} ms after start", crate::logging::since_start().as_millis());
        app
    }

    /// The tabs a window starts with: what it was asked for, else the last ones if they're to be reopened, else Home.
    fn first_tabs(&mut self, wanted: Wanted, home: PathBuf) {
        let mut locs: Vec<Loc> = Vec::new();
        if wanted.this_pc {
            locs.push(Loc::ThisPc);
        } else if let Some(p) = wanted.dir {
            locs.push(Loc::Dir(p));
        } else if self.picker.is_none() && (self.shot.is_none() || test_real_settings()) && self.settings.restore_tabs {
            // a look for each tab, and no more than this in all: a server that's down can say so once the window is up
            let deadline = Instant::now() + Duration::from_millis(400);
            locs.extend(self.settings.tabs.iter().filter_map(|p| {
                if p.as_os_str() == THIS_PC_TAB {
                    return Some(Loc::ThisPc);
                }
                if fsx::is_remote(p) {
                    return Some(Loc::Dir(p.clone()));
                }
                let wait = deadline.saturating_duration_since(Instant::now());
                (target::kind_within(p, wait) != target::PathKind::Missing).then(|| Loc::Dir(p.clone()))
            }));
        }
        if locs.is_empty() {
            locs.push(Loc::Dir(home));
        }
        if self.settings.no_tabs {
            locs.truncate(1);
        }
        for l in locs {
            self.open_tab(l, false);
        }
        self.active = 0;
        self.tabs[0].select_after_load = wanted.select;
        self.panes = None;
        if self.settings.two_panes {
            self.set_panes(true, None);
        }
    }

    /// The window kept ready for Win + E: waits out of sight, takes the place it's asked for, draws it, and a frame
    /// later is an ordinary window in front. See `ready.rs`. Called at the start of each frame.
    #[cfg(windows)]
    fn ready_window(&mut self, ctx: &egui::Context) {
        use daleris_integration::pipe::Request;
        // started by the launcher for Win + E or a folder: in front, as Windows often leaves a new window behind
        // Not once it took so long that the person has gone on to something else: Windows then flashes it instead.
        if self.hwnd != 0 && crate::ready::FRONT_ON_START.swap(false, Ordering::SeqCst) && crate::logging::since_start() < Duration::from_secs(8) {
            let how = daleris_integration::front::bring_to_front(self.hwnd);
            log::info!("first window in front {} ms after start ({how:?})", crate::logging::since_start().as_millis());
        }
        if self.ready.is_none() && crate::ready::claimed() && self.hwnd != 0 {
            READY_WAITING.store(true, Ordering::Relaxed);
            self.ready = crate::ready::Ready::begin(ctx, self.hwnd);
        }
        let Some(ready) = self.ready.as_mut() else { return };
        if ready.reveal_next {
            crate::ready::reveal(self.hwnd, ready.asked_at);
            self.ready = None;
            READY_WAITING.store(false, Ordering::Relaxed);
            log::info!("the window kept ready is shown");
            self.updater = Some(crate::update::Updater::start(ctx.clone(), self.auto_update_on.clone()));
            crate::ready::start_next();
            return;
        }
        ready.keep_out_of_taskbar(self.hwnd);
        if !ready.still_current() {
            log::info!("the window kept ready is no longer wanted, or Daleris changed: ending it");
            std::process::exit(0);
        }
        let Some(request) = ready.take_request() else { return };
        ready.reveal_next = true;
        crate::ready::place_where_pointer_is(self.hwnd);
        // what has changed since sign-in, as a window started now would see it
        self.settings = Settings::load();
        *self.saved_body.borrow_mut() = self.settings.body();
        self.apply_theme();
        let mut wanted = Wanted::default();
        match request {
            Request::Show => {}
            Request::ThisPc => wanted.this_pc = true,
            Request::Open(p) => wanted.dir = Some(PathBuf::from(p)),
            Request::Select(p) => {
                let p = PathBuf::from(p);
                wanted.select = p.file_name().map(|n| n.to_string_lossy().into_owned());
                wanted.dir = p.parent().map(Path::to_path_buf);
            }
        }
        let home = self.places.iter().find(|p| p.name == "Home").map(|p| p.path.clone()).unwrap_or_else(|| PathBuf::from("C:\\")); // i18n-ignore: place name compared as a key
        self.tabs.clear();
        self.first_tabs(wanted, home);
        ctx.request_repaint();
    }

    // ------------------------------------------------------------------ tabs & loading

    /// Without tabs, only the first place a window shows opens here: a page such as Settings takes the place of the folder
    /// in front, with Back leading to it again, and anything else gets a window of its own.
    fn open_tab(&mut self, loc: Loc, activate: bool) {
        if self.settings.no_tabs && self.picker.is_none() && !self.tabs.is_empty() {
            if loc.is_page() {
                let ai = self.active;
                let mut t = std::mem::replace(&mut self.tabs[ai], Tab::new(0, Loc::ThisPc));
                self.navigate(&mut t, loc);
                self.tabs[ai] = t;
            } else {
                self.new_window_with(&loc, None, None);
            }
            return;
        }
        self.push_tab(loc);
        if activate {
            self.active = self.tabs.len() - 1;
        }
    }

    /// A tab after the others. Gives back its id.
    fn push_tab(&mut self, loc: Loc) -> u64 {
        let mut t = Tab::new(self.next_id, loc);
        self.next_id += 1;
        if !self.settings.nested_search {
            t.scope = Scope::ThisFolder;
        }
        self.start_load(&mut t, false);
        let id = t.id;
        self.tabs.push(t);
        id
    }

    fn start_load(&mut self, t: &mut Tab, refresh: bool) {
        t.cancel.store(true, Ordering::Relaxed);
        t.cancel = Arc::new(AtomicBool::new(false));
        t.generation += 1;
        if !std::mem::take(&mut t.quiet) {
            t.error = None;
        }
        t.retry_at = None;
        t.stalled = false;
        t.probe_since = None;
        t.probe_at = Instant::now() + PROBE_EVERY;
        t.incoming.clear();
        t.refresh_at = None;
        t.load_start = Instant::now();
        if !refresh {
            t.opened = t.load_start;
            t.load_time = None;
            self.drop_thumbs();
            let_go(std::mem::take(&mut t.entries));
            t.view.clear();
            t.order.clear();
            t.order_for = None;
            t.stamp += 1;
            t.shown_of = 0;
            if let Loc::Dir(p) = &t.loc {
                t.set_spec(self.spec_for(p));
            }
            t.sel.clear();
            t.sel_info = (0, 0);
            t.cursor = None;
            t.anchor = None;
            t.held = None;
            t.rename = None;
            t.search = None;
            t.query.clear();
            t.scroll_to = Some(0);
        }
        t.refreshing = refresh;
        match t.loc.clone() {
            Loc::ThisPc | Loc::Settings | Loc::Downloads | Loc::Duplicates => {
                t.loading = false;
                t.watcher = None;
                t.watched = None;
                t.in_cloud = false;
                self.refresh_drives();
            }
            Loc::Dir(p) => {
                t.loading = true;
                t.in_cloud = self.clouds.iter().any(|c| fsx::is_under(&p, &c.path));
                let (tx, id, generation, cancel, ctx) = (self.tx.clone(), t.id, t.generation, t.cancel.clone(), self.ctx.clone());
                let p2 = p.clone();
                // Watching starts once the folder has been read: on a dead server that too can hang.
                if t.watched.as_deref() != Some(p.as_path()) {
                    t.watcher = None;
                    t.watched = None;
                }
                // a folder's total size is known in the window only, so such a list is sorted there
                let spec = Some(t.spec()).filter(|s| s.key != SortKey::Size || !self.settings.folder_sizes);
                bg::submit(&p, "list", move || {
                    // the person left while this was waiting its turn
                    if cancel.load(Ordering::Relaxed) {
                        return;
                    }
                    let begun = Instant::now();
                    let mut rows: Vec<SortRow> = Vec::new();
                    let mut list = || {
                        rows.clear();
                        // most folders are read within a frame and shown in one go; a long one shows what there is so
                        // far, now and then
                        let (mut held, mut next) = (Vec::new(), Duration::from_millis(15));
                        let r = fsx::list_dir(&p2, &cancel, |mut batch| {
                            if let Some(s) = spec {
                                let n = rows.len();
                                rows.extend(batch.iter().enumerate().map(|(i, e)| SortRow::of(n + i, e, s.key)));
                            }
                            held.append(&mut batch);
                            if begun.elapsed() >= next {
                                next = begun.elapsed() + Duration::from_millis(100);
                                let _ = tx.send(Msg::Batch { tab: id, generation, batch: std::mem::take(&mut held) });
                                ctx.request_repaint();
                            }
                        });
                        if !held.is_empty() {
                            let _ = tx.send(Msg::Batch { tab: id, generation, batch: held });
                        }
                        r
                    };
                    let mut r = list();
                    // Windows doesn't always connect a mapped drive by itself. No prompt here: nobody asked for one.
                    if matches!(&r, Err(e) if e.kind == FailKind::Disconnected) && !cancel.load(Ordering::Relaxed) {
                        match fsx::reconnect_for(&p2, 0, false) {
                            Ok(()) => {
                                let _ = tx.send(Msg::DrivesChanged);
                                r = list();
                            }
                            // the server answered, and said what's wrong with the account: that's what to show
                            Err(e) if matches!(e.kind, FailKind::SignIn | FailKind::PasswordExpired | FailKind::AccountLocked | FailKind::OtherUser | FailKind::AccessDenied) => r = Err(e),
                            Err(_) => {}
                        }
                    }
                    // a drive that can't be read may be one BitLocker keeps locked, which can be unlocked from here
                    if let Err(e) = &mut r {
                        if matches!(e.kind, FailKind::NotReady | FailKind::Other) && !fsx::is_network_path(&p2) && p2.ancestors().last().is_some_and(fsx::bitlocker_locked) {
                            e.kind = FailKind::Locked;
                        }
                    }
                    let (count, listed) = (rows.len(), begun.elapsed());
                    let sorted = spec.map(|s| (s, listing::sorted_indexes(rows, s)));
                    log::debug!("{count} items read in {} ms, sorted {} ms after that", listed.as_millis(), (begun.elapsed() - listed).as_millis());
                    let _ = tx.send(Msg::Done { tab: id, generation, err: r.err(), sorted });
                    ctx.request_repaint();
                });
            }
        }
    }

    /// The sort a folder opens with.
    fn spec_for(&self, folder: &Path) -> SortSpec {
        let s = &self.settings;
        let downloads = self.places.iter().find(|p| p.name == "Downloads").map(|p| p.path.as_path()); // i18n-ignore: place name compared as a key
        listing::sort_for(Some(folder), &s.folder_sorts, &s.folder_firsts, downloads, s.downloads_newest, SortSpec { key: s.sort_key, asc: s.sort_asc, dirs_first: s.dirs_first })
    }

    /// The person chose how this folder is sorted: from now on, that's how it's sorted, wherever it opens.
    fn set_sort(&mut self, t: &mut Tab, spec: SortSpec) {
        t.set_spec(spec);
        t.dirty = true;
        self.sort_search(t);
        if !t.searching() {
            if let Some(d) = t.dir() {
                self.settings.folder_sorts.insert(folder_key(d), spec);
                // a list nobody will go through by hand. It only needs to not grow forever.
                while self.settings.folder_sorts.len() > 2000 {
                    self.settings.folder_sorts.pop_first();
                }
                while self.settings.folder_firsts.len() > 2000 {
                    self.settings.folder_firsts.pop_first();
                }
                self.save_settings();
            }
        }
        // other tabs on this folder follow
        if let Some(d) = t.dir().map(Path::to_path_buf) {
            for o in self.tabs.iter_mut().filter(|o| o.dir().is_some_and(|x| fsx::same_path(x, &d))) {
                o.set_spec(spec);
                o.dirty = true;
            }
        }
    }

    fn folder_has_own_sort(&self, t: &Tab) -> bool {
        t.dir().is_some_and(|d| self.settings.folder_sorts.contains_key(&folder_key(d)) || self.settings.folder_firsts.contains_key(&folder_key(d)))
    }

    /// Back to what this folder would have if nobody had chosen anything for it.
    fn reset_sort(&mut self, t: &mut Tab) {
        let Some(d) = t.dir().map(Path::to_path_buf) else { return };
        self.settings.folder_sorts.remove(&folder_key(&d));
        self.settings.folder_firsts.remove(&folder_key(&d));
        self.save_settings();
        let spec = self.spec_for(&d);
        t.set_spec(spec);
        t.dirty = true;
        for o in self.tabs.iter_mut().filter(|o| o.dir().is_some_and(|x| fsx::same_path(x, &d))) {
            o.set_spec(spec);
            o.dirty = true;
        }
    }

    /// What a network path points at: `\\server\share` for a mapped drive too.
    fn remote_of(&self, p: &Path) -> Option<String> {
        if let Some((site, _)) = crate::remote::of(p).filter(|_| fsx::is_remote(p)) {
            return Some(site.says());
        }
        let s = p.to_string_lossy();
        if s.starts_with(r"\\") {
            let mut parts = s.trim_start_matches('\\').splitn(3, '\\');
            return match (parts.next(), parts.next()) {
                (Some(a), Some(b)) if !b.is_empty() => Some(format!(r"\\{a}\{b}")),
                (Some(a), _) => Some(format!(r"\\{a}")),
                _ => None,
            };
        }
        self.drive_for(p).filter(|d| d.kind == DriveKind::Network).and_then(|d| d.remote.clone())
    }

    /// Is this network drive unavailable, as far as can be told without waiting for it?
    fn drive_offline(&self, d: &Drive) -> bool {
        d.kind == DriveKind::Network && (d.disconnected || (d.checked && !d.ready) || self.drive_wait.get(&d.letter).is_some_and(|w| w.elapsed() >= DRIVE_SLOW))
    }

    /// The window's frame was cut short by a bug. It's in the log; all that's left to do is keep the window usable.
    fn recover_from_panic(&mut self) {
        self.acts.clear();
        self.popup = None;
        if self.tabs.get(self.active).is_some_and(|t| t.id == 0) {
            let mut t = Tab::new(self.next_id, Loc::ThisPc);
            self.next_id += 1;
            self.start_load(&mut t, false);
            self.tabs[self.active] = t;
        }
        self.toast(tr("Something went wrong in this window, and the tab was reset. The details are in the log."), true);
    }

    fn navigate(&mut self, t: &mut Tab, loc: Loc) {
        if t.loc == loc && !t.searching() {
            return;
        }
        let old = std::mem::replace(&mut t.loc, loc);
        // going up: highlight the folder we came from
        if let (Loc::Dir(o), Loc::Dir(n)) = (&old, &t.loc) {
            if o.parent() == Some(n.as_path()) {
                t.select_after_load = o.file_name().map(|s| key_of(s).into_owned());
            }
        }
        t.back.push(old);
        t.fwd.clear();
        self.editing_address = None;
        self.start_load(t, false);
    }

    /// Forgets the previews that were asked for and nobody has begun with. What's still on the screen asks again.
    fn drop_thumbs(&mut self) {
        for k in self.loader.clear_thumbs() {
            self.icon_asked.remove(&k);
            self.icons.remove(&k);
            // not only the list asks, and what did before it in this frame has to be drawn once more
            self.ctx.request_repaint();
        }
    }

    /// Notices a drive coming or going, such as a USB stick, as it happens. The window only draws when something
    /// happens in it, so without this a new drive waited for the next mouse move.
    fn watch_drives(&self) {
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        #[cfg(windows)]
        crate::shellns::watch_devices({
            let ctx = ctx.clone();
            move || ctx.request_repaint()
        });
        bg::spawn("drive-watch", move || {
            let mut last = fsx::drive_signature();
            loop {
                std::thread::sleep(Duration::from_millis(250));
                let now = fsx::drive_signature();
                if now != last {
                    last = now;
                    if tx.send(Msg::DrivesChanged).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                }
            }
        });
    }

    /// The window's thread only draws and hears the person: whatever else takes time, a look at the disk included, is
    /// done by `job` away from it, on the lane of `path`, and `then` takes what came of it once it's there.
    fn away<T: Send + 'static>(&self, path: &Path, name: &str, job: impl FnOnce() -> T + Send + 'static, then: impl FnOnce(&mut App, T) + Send + 'static) {
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        bg::submit(path, name, move || {
            shell::init_com();
            let done = job();
            let _ = tx.send(Msg::Then(Box::new(move |app| then(app, done))));
            ctx.request_repaint();
        });
    }

    /// For what shows a window of its own and takes as long as the person does: on no lane, so nothing waits for it.
    fn aside<T: Send + 'static>(&self, name: &str, job: impl FnOnce() -> T + Send + 'static, then: impl FnOnce(&mut App, T) + Send + 'static) {
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        bg::spawn(name, move || {
            shell::init_com();
            let done = job();
            let _ = tx.send(Msg::Then(Box::new(move |app| then(app, done))));
            ctx.request_repaint();
        });
    }

    /// Asks for a folder.
    fn pick_folder(&self, then: impl FnOnce(&mut App, PathBuf) + Send + 'static) {
        self.aside("pick-folder", shell::pick_folder, move |app, p| {
            if let Some(p) = p {
                then(app, p);
            }
        });
    }

    /// Does something with a tab that may have been closed meanwhile.
    fn with_tab(&mut self, id: u64, f: impl FnOnce(&mut App, &mut Tab)) {
        let Some(i) = self.tabs.iter().position(|t| t.id == id) else { return };
        let mut t = std::mem::replace(&mut self.tabs[i], Tab::new(0, Loc::ThisPc));
        f(self, &mut t);
        self.tabs[i] = t;
    }

    fn refresh_drives(&mut self) {
        self.look_at_drives(true);
    }

    /// The drive list right away, and each drive's details as they come, however long that drive takes. A drive that
    /// is still being looked at isn't looked at again, however often this is called. `all`: not only the network
    /// drives and new ones, which wakes up other drives that have gone to sleep.
    fn look_at_drives(&mut self, all: bool) {
        static LOOKING: std::sync::Mutex<Vec<char>> = std::sync::Mutex::new(Vec::new());
        if self.drives_busy.swap(true, Ordering::AcqRel) {
            // a drive that came while the last look was still going would otherwise wait for the next poll
            self.drives_again = Some(all || self.drives_again == Some(true));
            return;
        }
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        let busy = self.drives_busy.clone();
        let known: Vec<char> = self.drives.iter().map(|d| d.letter).collect();
        let started = bg::spawn("drives", move || {
            let quick = fsx::drives_quick();
            // before any of them is looked at, so that each is on a lane of its own: a dead one stays there for good
            fsx::set_network_roots(quick.iter().filter(|d| d.kind == DriveKind::Network).map(|d| d.root.clone()).collect());
            // free before the list arrives, so a look asked for meanwhile can start when it does
            busy.store(false, Ordering::Release);
            let _ = tx.send(Msg::Drives(quick.clone()));
            ctx.request_repaint();
            for mut d in quick {
                if d.checked || !(all || d.kind == DriveKind::Network || !known.contains(&d.letter)) {
                    continue;
                }
                {
                    let mut looking = LOOKING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    if looking.contains(&d.letter) {
                        continue;
                    }
                    looking.push(d.letter);
                }
                let (tx, ctx, root) = (tx.clone(), ctx.clone(), d.root.clone());
                bg::submit(&root, "drive", move || {
                    fsx::drive_details(&mut d);
                    // a USB stick gets its letter a moment before Windows can read it: look again for a few seconds
                    for _ in 0..8 {
                        if d.ready || d.locked || !matches!(d.kind, DriveKind::Removable | DriveKind::Fixed) {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(500));
                        fsx::drive_details(&mut d);
                    }
                    LOOKING.lock().unwrap_or_else(std::sync::PoisonError::into_inner).retain(|l| *l != d.letter);
                    let _ = tx.send(Msg::DriveDetail(d));
                    ctx.request_repaint();
                });
            }
        });
        if !started {
            self.drives_busy.store(false, Ordering::Release);
        }
    }

    fn refresh_clouds(&mut self) {
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        bg::spawn("clouds", move || {
            let _ = tx.send(Msg::Clouds(fsx::cloud_roots()));
            ctx.request_repaint();
        });
    }

    fn pump(&mut self) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Then(then) => then(self),
                Msg::Sorted { tab, token, order, made_for } => {
                    if let Some(t) = self.tabs.iter_mut().find(|t| t.id == tab && t.sort_token == token) {
                        t.sorting = false;
                        t.dirty = true;
                        if made_for == (t.spec(), t.entries.len(), t.stamp) {
                            t.order = order;
                            t.order_for = Some(made_for);
                        }
                    }
                }
                Msg::Probe { tab, generation, result } => {
                    if let Some(t) = self.tabs.iter_mut().find(|t| t.id == tab && t.generation == generation) {
                        t.probe_since = None;
                        t.stalled = false;
                        t.probe_at = Instant::now() + PROBE_EVERY;
                        if let Err(e) = result {
                            log::warn!("{} went away: {}", t.loc.path().map_or_else(|| t.loc.title(), crate::logging::private), e.detail);
                            t.retry_wait = FIRST_RETRY;
                            t.retry_at = e.may_recover().then(|| Instant::now() + FIRST_RETRY);
                            t.error = Some(e);
                            t.watcher = None;
                            t.watched = None;
                        }
                    }
                }
                Msg::Reconnected { tab, result } => {
                    if let Some(t) = self.tabs.iter_mut().find(|t| t.id == tab) {
                        t.reconnecting = false;
                        match result {
                            Ok(()) => t.refresh_at = Some(Instant::now()),
                            // the person said no to the password prompt: nothing has changed
                            Err(e) if e.kind == FailKind::Cancelled => {}
                            Err(e) => t.error = Some(e),
                        }
                    }
                    self.look_at_drives(false);
                }
                Msg::Recycled { busy, asked, left, gone, no_bin, result } => {
                    self.activity.ends(busy, !gone.is_empty() && result.is_ok());
                    self.sizer.clear();
                    self.search_follows(asked.clone(), Vec::new());
                    self.duplicates_recycled(asked, left, &no_bin);
                    if !gone.is_empty() {
                        crate::history::note_aside(crate::history::Deed::Recycle, gone.clone(), Vec::new());
                        self.did(ops::Did::Recycle(gone));
                    }
                    // deleting for good is another thing than what was asked for, so it's asked about
                    if !no_bin.paths.is_empty() {
                        // duplicates that were still being asked about stay
                        if let Some(before) = self.confirm_delete.replace(no_bin).filter(|b| b.copies.is_some()) {
                            self.duplicates_over(before.paths);
                        }
                    }
                    if let Err(e) = result {
                        self.went_wrong(I_DELETE, e.clone(), String::new(), None);
                        self.toast(e, true);
                    }
                }
                Msg::Ejected { drive, result } => self.ejected(drive, result),
                Msg::DrivesChanged => self.look_at_drives(false),
                Msg::FileText(r) => match r {
                    Ok(text) => {
                        shell::clipboard_set_text(&text);
                        self.toast(tr("File contents copied"), false);
                    }
                    Err(e) => self.toast(trf!("Couldn't read the file: {error}", error = e), true),
                },
                Msg::Batch { tab, generation, batch } => {
                    if let Some(t) = self.tabs.iter_mut().find(|t| t.id == tab && t.generation == generation) {
                        if t.refreshing {
                            t.incoming.extend(batch);
                        } else {
                            t.entries.extend(batch);
                            t.dirty = true;
                        }
                    }
                }
                Msg::Presence { tab, open } => {
                    if let Some(t) = self.tabs.iter_mut().find(|t| t.id == tab) {
                        t.open_here = open;
                    }
                }
                Msg::Marks { tab, notes } => {
                    self.faces.extend(notes.faces);
                    if let Some(t) = self.tabs.iter_mut().find(|t| t.id == tab) {
                        t.marks = notes.transit;
                        t.open_notes = notes.open;
                    }
                }
                Msg::Done { tab, generation, err, sorted } => {
                    // a drive that couldn't be read when it came can be now: formatted, or a card put in
                    if err.is_none() && self.tabs.iter().find(|t| t.id == tab).and_then(Tab::dir).is_some_and(|p| self.drives.iter().any(|d| d.checked && !d.ready && d.kind != DriveKind::Network && fsx::is_under(p, &d.root))) {
                        self.look_at_drives(true);
                    }
                    let (mut to_ask, mut same_items) = (None, false);
                    if let Some(t) = self.tabs.iter_mut().find(|t| t.id == tab && t.generation == generation) {
                        if t.refreshing {
                            if err.is_none() {
                                // anything that grew, shrank or turned up since the last look is being written by someone
                                let before: HashMap<&str, u64> = t.entries.iter().map(|e| (&*e.lower, e.size)).collect();
                                let now = Instant::now();
                                // a folder on a server is only read again after something was done there from here
                                let far = t.dir().is_some_and(fsx::is_remote);
                                let changed: Vec<(String, u64, u64)> = t
                                    .incoming
                                    .iter()
                                    .filter(|e| !far && !e.is_dir && !crate::marks::is_mark(&e.name) && before.get(&*e.lower) != Some(&e.size))
                                    .map(|e| (e.lower.to_string(), before.get(&*e.lower).copied().unwrap_or(0), e.size))
                                    .collect();
                                same_items = t.entries.len() == t.incoming.len() && t.incoming.iter().all(|e| before.contains_key(&*e.lower));
                                drop(before);
                                for (k, was, size) in changed {
                                    let g = t.growing.entry(k).or_insert(Growth { first: now, first_size: was, last: now, size });
                                    // a pause long enough to have stopped counts as starting again
                                    if g.last.elapsed() > Duration::from_secs(8) {
                                        *g = Growth { first: now, first_size: was, last: now, size };
                                    }
                                    g.last = now;
                                    g.size = size;
                                }
                                if t.held.is_none() && !t.searching() {
                                    t.held = Some(t.on());
                                }
                                t.entries = std::mem::take(&mut t.incoming);
                                t.order.clear();
                                t.order_for = None;
                                t.stamp += 1;
                            }
                            t.refreshing = false;
                        }
                        t.loading = false;
                        t.load_time = Some(t.load_start.elapsed());
                        if let Some((spec, order)) = sorted.filter(|(s, o)| *s == t.spec() && o.len() == t.entries.len()) {
                            t.order = order;
                            t.order_for = Some((spec, t.entries.len(), t.stamp));
                            // one still being sorted for what had come in till now isn't needed
                            t.sort_token += 1;
                            t.sorting = false;
                        }
                        match &err {
                            None => {
                                t.retry_wait = FIRST_RETRY;
                                t.retry_at = None;
                                // who has what open: look again now the listing is here. For the same items a look is going on
                                t.presence_known &= same_items;
                                // other people's notes, read off the window's thread as the folder may be on a slow server
                                let far = t.dir().is_some_and(fsx::is_remote);
                                let notes: Vec<String> = t.entries.iter().filter(|e| !far && crate::marks::is_mark(&e.name)).map(|e| e.name.to_string()).collect();
                                if notes.is_empty() {
                                    t.marks.clear();
                                    t.open_notes.clear();
                                } else if let Loc::Dir(p) = &t.loc {
                                    let (tx, id, ctx, dir) = (self.tx.clone(), t.id, self.ctx.clone(), p.clone());
                                    bg::submit(p, "notes", move || {
                                        let _ = tx.send(Msg::Marks { tab: id, notes: crate::marks::read_all(&dir, &notes) });
                                        ctx.request_repaint();
                                    });
                                }
                                if let (Loc::Dir(p), None, false) = (&t.loc, &t.watcher, far || archives::in_archive(t)) {
                                    let (tx, id, ctx) = (self.tx.clone(), t.id, self.ctx.clone());
                                    t.watcher = Some(fsx::watch(p, move || {
                                        let _ = tx.send(Msg::Changed { tab: id });
                                        ctx.request_repaint();
                                    }));
                                    t.watched = Some(p.clone());
                                }
                            }
                            Some(e) => {
                                log::warn!("{} can't be opened: {}", t.loc.path().map_or_else(|| t.loc.title(), crate::logging::private), e.detail);
                                t.watcher = None;
                                t.watched = None;
                                // again and again, less and less often, until it answers
                                t.retry_at = e.may_recover().then(|| Instant::now() + t.retry_wait);
                                t.retry_wait = (t.retry_wait * 2).min(LAST_RETRY);
                            }
                        }
                        if let (Some(dir), Some(FailKind::SignIn | FailKind::Unproven)) = (t.dir().filter(|d| fsx::is_remote(d)), err.as_ref().map(|e| e.kind)) {
                            to_ask = Some(dir.to_path_buf());
                        }
                        t.error = err;
                        t.dirty = true;
                    }
                    if let Some(dir) = to_ask.filter(|_| self.tabs.get(self.active).is_some_and(|t| t.id == tab)) {
                        self.ask_server(&dir);
                    }
                    self.say_if_not_kept();
                }
                Msg::Changed { tab } => {
                    if let Some(t) = self.tabs.iter_mut().find(|t| t.id == tab) {
                        t.changed(Instant::now());
                    }
                }
                Msg::Drives(d) => {
                    let old = std::mem::take(&mut self.drives);
                    self.drives = d
                        .into_iter()
                        .map(|n| match old.iter().find(|o| o.letter == n.letter && o.checked && !n.checked) {
                            // what's known until the new look comes back
                            Some(o) => Drive { remote: n.remote.clone(), disconnected: n.disconnected, ..o.clone() },
                            None => n,
                        })
                        .collect();
                    self.drive_wait.retain(|l, _| self.drives.iter().any(|d| d.letter == *l));
                    for d in self.drives.iter().filter(|d| d.kind == DriveKind::Network && !d.checked) {
                        self.drive_wait.entry(d.letter).or_insert_with(Instant::now);
                    }
                    log::debug!("drives: {}", self.drives.iter().map(|d| d.letter).collect::<String>());
                    if let Some(all) = self.drives_again.take() {
                        self.look_at_drives(all);
                    }
                }
                Msg::DriveDetail(d) => {
                    self.drive_wait.remove(&d.letter);
                    if let Some(x) = self.drives.iter_mut().find(|x| x.letter == d.letter) {
                        d.ready.then(|| log::debug!("{} is available", d.title()));
                        *x = Drive { disconnected: x.disconnected && !d.ready, ..d };
                    }
                }
                Msg::Clouds(c) => {
                    self.clouds = c;
                    for t in &mut self.tabs {
                        if let Loc::Dir(p) = &t.loc {
                            t.in_cloud = self.clouds.iter().any(|c| fsx::is_under(p, &c.path));
                        }
                    }
                }
                Msg::Connected(r) => match r {
                    Ok(p) => {
                        self.refresh_drives();
                        self.toast(trf!("Connected: {place}", place = p.display()), false);
                        self.acts.push(Act::Navigate(Loc::Dir(p)));
                    }
                    Err(e) => self.toast(e, true),
                },
                Msg::Transfer(news) => self.transfer_news(news),
                Msg::OpDone(r) => {
                    // copies, moves and deletes change folder sizes
                    self.sizer.clear();
                    self.duplicates_back();
                    self.search_follows(Vec::new(), Vec::new());
                    // a phone tells about changes late, if at all: look again
                    for t in self.tabs.iter_mut().filter(|t| t.dir().is_some_and(|d| fsx::is_shell(d) || fsx::is_remote(d))) {
                        t.refresh_at = Some(Instant::now());
                    }
                    if let Err(e) = r {
                        self.went_wrong(I_COPY, e.clone(), String::new(), None);
                        self.toast(e, true);
                    }
                }
                Msg::PropSize { generation, bytes, files, dirs, done } => {
                    if let Some(p) = self.props.as_mut().filter(|p| p.generation == generation) {
                        p.size = (bytes, files, dirs, done);
                    }
                }
                Msg::Preview { generation, content, copy } => {
                    if generation == self.preview.generation {
                        self.preview.reading = false;
                        self.preview.copy = copy;
                        self.preview.content = content;
                    }
                }
            }
        }
        // of no use to anybody any more
        self.indexes.retain(|i| !i.is_done() || i.age() < search::INDEX_LASTS);
        self.loader.keep_going();
        while let Ok(r) = self.loader.rx.try_recv() {
            self.icon_asked.remove(&r.key);
            if let Some(tn) = r.type_name {
                // a type has one name, whatever size its icon was fetched at
                self.type_names.insert(r.key.split('|').next().unwrap_or(&r.key).to_string(), tn);
            }
            self.nobody_knows.extend(r.nobody_knows);
            // a photo that's still being written has no preview yet, and Windows gives its plain icon in its place
            let too_early = r.key.starts_with("t:") && !r.img.as_ref().is_some_and(|i| fills_its_corners(i.w, i.h, &i.rgba)) && self.just_arrived(&r.key);
            let slot = match r.img {
                Some(img) => {
                    if r.key.starts_with("t:") && fills_its_corners(img.w, img.h, &img.rgba) {
                        self.solid_thumbs.insert(r.key.clone());
                    }
                    let ci = if img.premultiplied {
                        egui::ColorImage::from_rgba_premultiplied([img.w, img.h], &img.rgba)
                    } else {
                        egui::ColorImage::from_rgba_unmultiplied([img.w, img.h], &img.rgba)
                    };
                    if too_early {
                    } else if let Some((_, n)) = self.icon_retry.remove(&r.key) {
                        log::info!("Windows gave the icon for {} on try {}", crate::logging::private(&r.key), n + 1);
                    }
                    let opts = egui::TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..egui::TextureOptions::LINEAR };
                    Slot::Ready(self.ctx.load_texture(&r.key, ci, opts))
                }
                None => {
                    if is_system_icon_key(&r.key) {
                        let now = self.ctx.input(|i| i.time);
                        let e = self.icon_retry.entry(r.key.clone()).or_insert((now, 0));
                        *e = (now, e.1 + 1);
                        log::warn!("Windows gave no icon for {} (try {})", crate::logging::private(&r.key), e.1);
                    }
                    Slot::Failed
                }
            };
            if too_early {
                let now = self.ctx.input(|i| i.time);
                let n = self.icon_retry.get(&r.key).map_or(0, |(_, n)| n + 1);
                self.icon_retry.insert(r.key.clone(), (now, n));
                self.ctx.request_repaint_after(Duration::from_secs_f64(icon_retry_after(n)));
            }
            self.icons.insert(r.key.clone(), slot);
            if r.key.starts_with("t:") && !self.thumb_order.contains(&r.key) {
                self.thumb_order.push_back(r.key);
                let sizes: Vec<usize> = self.thumb_order.iter().map(|k| if let Some(Slot::Ready(t)) = self.icons.get(k) { t.byte_size() } else { 0 }).collect();
                // two lists can be on the screen
                let shown = 2 * self.tabs.iter().map(|t| t.cols * t.lines).max().unwrap_or(0);
                for k in self.thumb_order.drain(..too_many_thumbs(&sizes, shown)) {
                    self.icons.remove(&k);
                    self.solid_thumbs.remove(&k);
                }
            }
        }
        let now = Instant::now();
        let due: Vec<usize> = self.tabs.iter().enumerate().filter(|(_, t)| t.refresh_at.is_some_and(|at| at <= now) && !t.loading).map(|(i, _)| i).collect();
        for i in due {
            let mut t = std::mem::replace(&mut self.tabs[i], Tab::new(0, Loc::ThisPc));
            self.start_load(&mut t, true);
            self.tabs[i] = t;
        }
        // one that's being read has a frame drawn when it's done
        if let Some(at) = self.tabs.iter().filter(|t| !t.loading).filter_map(|t| t.refresh_at).min() {
            self.ctx.request_repaint_after(at.saturating_duration_since(now));
        }
        self.look_after_network(now);
    }

    /// Things nobody asked for that keep the network side honest: trying a failed folder again, noticing a server
    /// that has gone away, and drives coming and going. Only the tab on screen: the others catch up when they're shown.
    fn look_after_network(&mut self, now: Instant) {
        let on_network = self.drives.iter().any(|d| d.kind == DriveKind::Network);
        if on_network && now.duration_since(self.drive_poll) >= DRIVE_POLL {
            self.drive_poll = now;
            self.look_at_drives(false);
        }
        let i = self.active.min(self.tabs.len().saturating_sub(1));
        let Some(t) = self.tabs.get_mut(i) else { return };
        if t.retry_at.is_some_and(|at| at <= now) && !t.loading && !t.reconnecting {
            let mut t = std::mem::replace(&mut self.tabs[i], Tab::new(0, Loc::ThisPc));
            t.quiet = true;
            self.start_load(&mut t, true);
            self.tabs[i] = t;
            return;
        }
        let Loc::Dir(p) = &t.loc else { return };
        // one Daleris speaks to itself isn't asked again and again: it hangs up when nobody needs it, and may
        if t.error.is_some() || t.loading || !fsx::is_network_path(p) || fsx::is_remote(p) {
            return;
        }
        match t.probe_since {
            Some(since) => {
                t.stalled = now.duration_since(since) >= PROBE_SLOW;
                self.ctx.request_repaint_after(Duration::from_secs(1));
            }
            None if now >= t.probe_at => {
                t.probe_since = Some(now);
                let (tx, ctx, tab, generation, path) = (self.tx.clone(), self.ctx.clone(), t.id, t.generation, p.clone());
                bg::submit(p, "probe", move || {
                    let result = fsx::check_folder(&path);
                    let _ = tx.send(Msg::Probe { tab, generation, result });
                    ctx.request_repaint();
                });
            }
            None => {}
        }
    }

    fn toast(&mut self, s: impl Into<String>, err: bool) {
        let s = s.into();
        if err {
            // it names the person's files, so only when DALERIS_LOG asks for more
            log::debug!("{s}");
        }
        self.toast = Some((s, Instant::now(), err));

    }

    fn type_name(&self, ext: &str, is_dir: bool) -> String {
        if is_dir {
            return tr("File folder").into();
        }
        // test hook for screenshots on a Windows in another language: Daleris's own names, not Windows's
        static OWN_NAMES: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let own = *OWN_NAMES.get_or_init(|| std::env::var_os("DALERIS_TEST_OWN_TYPE_NAMES").is_some());
        if let Some(t) = self.type_names.get(&format!("e:{ext}")).filter(|_| !own) {
            return t.clone();
        }
        if ext.is_empty() {
            tr("File").into()
        } else {
            trf!("{ext} File", ext = ext.to_uppercase())
        }
    }

    // ------------------------------------------------------------------ view building

    fn rebuild_view(&self, t: &mut Tab) {
        let begun = Instant::now();
        let filter = ((t.scope == Scope::ThisFolder || t.net_shallow) && !t.query.trim().is_empty()).then(|| if self.switches(t).regex { Query::regex_whole(&t.query, false) } else { Query::parse(&t.query, false) });
        self.ensure_order(t);
        let (show_hidden, hide_dots) = (self.settings.show_hidden, self.settings.hides_dotfiles());
        let picker = self.picker.as_ref();
        let panel = t.filter.is_active().then(|| t.filter.compile_now());
        // searching this folder only never finds what search never finds either
        let skip = filter.as_ref().and_then(|_| t.dir()).map(|d| (self.settings.search_skip(&policy::current()), d.to_path_buf()));
        let skip_all = skip.as_ref().is_some_and(|(s, d)| s.skips_start(d));
        let git = if t.filter.changed || self.settings.git_hide_ignored { self.git_rows(t).zip(t.dir().map(Path::to_path_buf)) } else { None };
        let mut v: Vec<u32> = Vec::with_capacity(t.order.len());
        let mut shown_of = 0;
        for &i in &t.order {
            let Some(e) = t.entries.get(i as usize) else { continue };
            // the notes are for Daleris, never for the list
            if !listing::is_visible(e.hidden(), e.is_dotfile(), show_hidden, hide_dots) || crate::marks::is_mark(&e.name) || picker.is_some_and(|p| !p.shows(&e.name, e.is_dir)) {
                continue;
            }
            let mark = git.as_ref().map(|(g, dir)| g.mark(&dir.join(e.os_name())));
            if self.settings.git_hide_ignored && mark.is_some_and(|m| m & crate::git::IGNORED != 0) {
                continue;
            }
            shown_of += 1;
            if t.filter.changed && mark.is_some_and(|m| m & crate::git::ANY_CHANGE == 0) {
                continue;
            }
            if skip_all || skip.as_ref().is_some_and(|(s, d)| s.skips(d, &e.name, e.attrs)) {
                continue;
            }
            if filter.as_ref().is_none_or(|q| search::matches_entry(q, e)) && panel.as_ref().is_none_or(|f| f.matches(&e.lower, e.ext(), e.is_dir, e.size, e.mtime)) {
                v.push(i);
            }
        }
        let on = t.held.take().unwrap_or_else(|| t.on());
        t.view = v;
        // in what a search found, both are numbers of something else
        if !t.searching() {
            t.stay_on(on);
        }
        t.shown_of = shown_of;
        let mut counts: HashMap<(&str, bool), usize> = HashMap::new();
        for &i in &t.view {
            let e = &t.entries[i as usize];
            *counts.entry((e.ext(), e.is_dir)).or_default() += 1;
        }
        t.type_stats = commonest(counts);
        if t.filter_open {
            let mut all: HashMap<&str, usize> = HashMap::new();
            // what the list could show, so a hidden lock file's ".ods#" isn't offered
            let shown = |e: &&Entry| listing::is_visible(e.hidden(), e.is_dotfile(), show_hidden, hide_dots) && !crate::marks::is_mark(&e.name);
            for e in t.entries.iter().filter(|e| !e.is_dir && !e.ext().is_empty()).filter(shown) {
                *all.entry(e.ext()).or_default() += 1;
            }
            t.type_stats_all = all.into_iter().map(|(e, n)| (e.to_string(), n)).collect();
        }
        t.last_rebuild = Instant::now();
        if begun.elapsed() > Duration::from_millis(4) {
            log::debug!("the list of {} was put together in {} ms", t.view.len(), begun.elapsed().as_millis());
        }
        // what Windows made is named by the person, as one of Daleris's own
        if t.awaits_new.as_ref().is_some_and(|(.., since)| since.elapsed() > Duration::from_secs(10)) {
            t.awaits_new = None;
        }
        if let Some(name) = t.awaits_new.as_ref().and_then(|(old, ending, _)| t.entries.iter().find(|e| e.lower.ends_with(ending.as_str()) && !old.contains(&*e.lower))).map(|e| e.name.to_string()) {
            t.awaits_new = None;
            if let Some(path) = t.dir().map(|d| d.join(&name)) {
                t.rename = Some(Rename { key: name.clone(), path, buf: name.clone(), focus: true });
                t.select_after_load = Some(name);
            }
        }
        if let Some(name) = t.select_after_load.take() {
            let find = |is: &dyn Fn(&Entry) -> bool| t.view.iter().position(|&i| is(&t.entries[i as usize]));
            if let Some(pos) = find(&|e| e.key() == name).or_else(|| find(&|e| e.name.eq_ignore_ascii_case(&name))) {
                log::debug!("selected {name} after loading");
                t.sel.clear();
                t.sel.insert(t.entries[t.view[pos] as usize].key().into_owned());
                t.cursor = Some(pos);
                t.anchor = Some(pos);
                t.scroll_to = Some(pos);
            } else if t.loading || t.refreshing {
                t.select_after_load = Some(name);
            }
        }
        if !t.loading && !t.searching() && !t.sel.is_empty() {
            let keys: HashSet<_> = t.entries.iter().map(Entry::key).collect();
            t.sel.retain(|k| keys.contains(k.as_str()));
        }
        self.update_sel_info(t);
    }

    /// Puts `t.order` in line with the sort and the entries. A big folder keeps its old order, with what's new at the
    /// end, until a thread has come back with the new one.
    fn ensure_order(&self, t: &mut Tab) {
        let made_for = (t.spec(), t.entries.len(), t.stamp);
        if t.order_for == Some(made_for) {
            return;
        }
        let n = t.entries.len();
        let big = n >= BIG_FOLDER;
        if big {
            let have = t.order.len().min(n);
            t.order.truncate(have);
            t.order.extend(have as u32..n as u32);
            if t.sorting {
                return;
            }
        }
        let base = t.dir().map(|d| d.to_path_buf()).unwrap_or_default();
        let by_size = t.sort == SortKey::Size && self.settings.folder_sizes;
        let rows: Vec<SortRow> = t
            .entries
            .iter()
            .enumerate()
            .map(|(i, e)| {
                let mut r = SortRow::of(i, e, made_for.0.key);
                // folders count with their total size, when known
                if e.is_dir && by_size {
                    r.size = self.sizer.known(&base.join(e.os_name())).unwrap_or(0);
                }
                r
            })
            .collect();
        if !big {
            t.order = listing::sorted_indexes(rows, made_for.0);
            t.order_for = Some(made_for);
            return;
        }
        t.sorting = true;
        t.sort_token += 1;
        let (tx, ctx, tab, token) = (self.tx.clone(), self.ctx.clone(), t.id, t.sort_token);
        if !bg::spawn("sort", move || {
            let order = listing::sorted_indexes(rows, made_for.0);
            let _ = tx.send(Msg::Sorted { tab, token, order, made_for });
            ctx.request_repaint();
        }) {
            t.sorting = false;
        }
    }

    fn update_sel_info(&self, t: &mut Tab) {
        if t.searching() {
            t.sel_info = (t.sel.len(), 0);
            return;
        }
        let mut size = 0;
        if !t.sel.is_empty() {
            let base = t.dir().map(|d| d.to_path_buf()).unwrap_or_default();
            for e in t.entries.iter().filter(|e| t.sel.contains(&*e.key())) {
                if !e.is_dir {
                    size += e.size;
                } else if self.settings.folder_sizes {
                    // selected folders add their total size once it's known
                    size += self.sizer.known(&base.join(e.os_name())).unwrap_or(0);
                }
            }
        }
        t.sel_info = (t.sel.len(), size);
    }

    fn row_count(&self, t: &Tab) -> usize {
        match &t.search {
            Some(s) => s.results.len(),
            None => t.view.len(),
        }
    }

    fn rows(&self, t: &Tab, range: std::ops::Range<usize>) -> Vec<Row> {
        match &t.search {
            Some(s) => {
                let data = s.index.data.read().unwrap();
                range
                    .filter_map(|i| s.results.get(i))
                    .map(|&ix| {
                        let it = data.items[ix as usize];
                        let name = data.name(ix).to_string();
                        let path = data.full_path(ix);
                        let is_dir = it.attrs & fsx::A_DIR != 0;
                        Row {
                            key: key_of(path.as_os_str()).into_owned(),
                            ext: ext_of(&name, is_dir),
                            name,
                            is_dir,
                            size: it.size,
                            mtime: it.mtime,
                            ctime: it.mtime,
                            attrs: it.attrs,
                            folder: Some(search::display_folder(&path)),
                            path,
                        }
                    })
                    .collect()
            }
            None => {
                let base = t.dir().map(|p| p.to_path_buf()).unwrap_or_default();
                range
                    .filter_map(|i| t.view.get(i))
                    .map(|&ix| {
                        let e = &t.entries[ix as usize];
                        Row {
                            key: e.key().into_owned(),
                            name: e.name.to_string(),
                            ext: ext_of(&e.name, e.is_dir),
                            is_dir: e.is_dir,
                            size: e.size,
                            mtime: e.mtime,
                            ctime: e.ctime,
                            attrs: e.attrs,
                            path: base.join(e.os_name()),
                            folder: None,
                        }
                    })
                    .collect()
            }
        }
    }

    fn selected_paths(&self, t: &Tab) -> Vec<PathBuf> {
        if t.searching() {
            let mut v: Vec<PathBuf> = t.sel.iter().map(|k| path_of_key(k)).collect();
            v.sort();
            v
        } else if let Some(d) = t.dir() {
            t.selected().map(|e| d.join(e.os_name())).collect()
        } else {
            Vec::new()
        }
    }

    /// What's selected, and which of it are folders, as the list has it.
    fn selected_kinds(&self, t: &Tab) -> Vec<(PathBuf, bool)> {
        if t.searching() {
            return self.rows(t, 0..self.row_count(t)).into_iter().filter(|r| t.sel.contains(&r.key)).map(|r| (r.path, r.is_dir)).collect();
        }
        let Some(d) = t.dir() else { return Vec::new() };
        t.selected().map(|e| (d.join(e.os_name()), e.is_dir)).collect()
    }

    fn cloud_of(&self, path: &Path, attrs: u32, t: &Tab) -> Cloud {
        let in_root = if t.searching() { self.clouds.iter().any(|c| fsx::is_under(path, &c.path)) } else { t.in_cloud };
        fsx::cloud_state(attrs, in_root)
    }

    // ------------------------------------------------------------------ icons

    /// The icon to ask Windows for, at `px` pixels; one of each size is kept, after a `|` no path can hold.
    fn icon_key(&self, path: &Path, ext: &str, is_dir: bool, attrs: u32, px: u32) -> (String, ImgReq) {
        let ps = path.to_string_lossy().to_string();
        let far = fsx::is_remote(path);
        if is_dir {
            let is_root = path.parent().is_none() || fsx::is_server_root(path).is_some();
            let special = attrs & (fsx::A_READONLY | fsx::A_SYSTEM) != 0 || self.places.iter().any(|p| fsx::same_path(&p.path, path)) || fsx::is_shell(path);
            if (is_root || special) && !far {
                let key = format!("p:{}|{px}", ps.to_lowercase());
                return (key.clone(), ImgReq::Icon { key, path: ps, by_attrs: false, is_dir, px });
            }
            let key = format!("dir|{px}");
            return (key.clone(), ImgReq::Icon { key, path: "folder".into(), by_attrs: true, is_dir, px });
        }
        let online_only = attrs & (fsx::A_RECALL_ON_DATA | fsx::A_OFFLINE) != 0;
        if PER_FILE_ICON.contains(&ext) && !online_only && !far {
            let key = format!("p:{}|{px}", ps.to_lowercase());
            return (key.clone(), ImgReq::Icon { key, path: ps, by_attrs: false, is_dir, px });
        }
        let key = format!("e:{ext}|{px}");
        (key.clone(), ImgReq::Icon { key, path: format!("x.{ext}"), by_attrs: true, is_dir, px })
    }

    /// Whether the file a preview's key is for turned up, or grew, in one of the tabs within the last seconds.
    fn just_arrived(&self, key: &str) -> bool {
        let name = name_in_key(key);
        self.tabs.iter().any(|t| t.growing.get(name).is_some_and(|g| g.last.elapsed() < Duration::from_secs(20)))
    }

    fn tex(&mut self, key: &str, req: impl FnOnce() -> ImgReq) -> Option<egui::TextureId> {
        let due = self.icon_retry.get(key).is_some_and(|&(at, n)| n < ICON_TRIES && self.ctx.input(|i| i.time) - at >= icon_retry_after(n));
        match self.icons.get(key) {
            // a plain icon where a preview may be ready by now: it stays until there's an answer
            Some(Slot::Ready(t)) if due => {
                let id = t.id();
                if let Some(e) = self.icon_retry.get_mut(key) {
                    e.0 = f64::MAX;
                }
                self.ask(key, req());
                Some(id)
            }
            Some(Slot::Ready(t)) => Some(t.id()),
            // a Windows icon that failed is asked for again, less often each time: Windows says "not yet" for a while
            // after signing in, and the built-in icon would otherwise stay for good
            Some(Slot::Failed) if due => {
                self.icons.insert(key.to_string(), Slot::Pending);
                self.ask(key, req());
                None
            }
            // no answer for long enough that the call has likely hung: asked again, as another worker takes over then
            Some(Slot::Pending) if self.icon_asked.get(key).is_some_and(|&(at, n)| n < 3 && self.ctx.input(|i| i.time) - at >= 15.0) => {
                log::warn!("no answer from Windows for the icon {} in 15 s; asking again", crate::logging::private(key));
                self.ask(key, req());
                None
            }
            Some(_) => None,
            None => {
                self.icons.insert(key.to_string(), Slot::Pending);
                self.ask(key, req());
                None
            }
        }
    }

    /// Where a new tab opens, as set in Settings, with `current` the tab in front. A folder that has gone shows its
    /// own message in the tab, as it would anywhere else.
    fn new_tab_loc(&self, current: &Loc) -> Loc {
        match self.settings.new_tab.as_str() {
            // the pages are there only once
            "same" if current.is_page() => Loc::ThisPc,
            "same" => current.clone(),
            "thispc" => Loc::ThisPc,
            "home" => self.home_loc(),
            folder => Loc::Dir(PathBuf::from(folder)),
        }
    }

    fn home_loc(&self) -> Loc {
        self.places.iter().find(|p| p.name == "Home").map_or(Loc::ThisPc, |p| Loc::Dir(p.path.clone())) // i18n-ignore: place name compared as a key
    }

    fn ask(&mut self, key: &str, req: ImgReq) {
        if is_system_icon_key(key) {
            let now = self.ctx.input(|i| i.time);
            let e = self.icon_asked.entry(key.to_string()).or_insert((now, 0));
            *e = (now, e.1 + 1);
        }
        self.loader.request(req);
    }

    fn place_of(&self, path: &Path) -> Option<&Place> {
        self.places.iter().find(|p| fsx::same_path(&p.path, path))
    }

    /// Texture from a custom icon pack (`<pack>\<name>.png`), loaded once and cached.
    fn pack_tex(&mut self, pack: &str, name: &str) -> Option<egui::TextureId> {
        let key = format!("pack:{pack}:{name}");
        if let Some(slot) = self.icons.get(&key) {
            return if let Slot::Ready(t) = slot { Some(t.id()) } else { None };
        }
        let file = settings_page::icon_pack_dir().join(pack).join(format!("{name}.png"));
        let slot = match settings_page::load_png(&file) {
            Some(img) => Slot::Ready(self.ctx.load_texture(&key, img, egui::TextureOptions::LINEAR)),
            None => Slot::Failed,
        };
        let id = if let Slot::Ready(t) = &slot { Some(t.id()) } else { None };
        self.icons.insert(key, slot);
        id
    }

    /// An icon of the built-in pack. Pictures are drawn once per size and kept, so they stay sharp and cheap.
    fn draw_builtin(&mut self, ui: &Ui, rect: Rect, target: &IconFor) {
        let pack = self.settings.gap_pack().unwrap_or(self.settings.pack()).to_string();
        self.draw_from(ui, rect, target, &pack);
    }

    /// `target`'s icon from one of Daleris's packs.
    fn draw_from(&mut self, ui: &Ui, rect: Rect, target: &IconFor, pack: &str) {
        let art = if pack == "phosphor" { phosphor_icons::resolve(target) } else { file_icons::resolve(target) };
        let Art::Picture { id, label, badge } = &art else {
            file_icons::paint_font_art(ui.painter(), rect, &art, target.dim);
            return;
        };
        // at exactly the size it's shown, so it's never resampled
        let side = (rect.height() * ui.ctx().pixels_per_point()).round().clamp(8.0, 256.0) as u32;
        let pack = if pack == file_icons::SHEETS_PACK { file_icons::SHEETS_PACK } else { "objects" };
        let key = format!("own:{pack}:{id}{}:{side}", badge.unwrap_or(""));
        if !self.icons.contains_key(&key) {
            let slot = match file_icons::picture(pack, id, side).and_then(|svg| file_icons::render_svg(svg, side)) {
                Some(mut img) => {
                    // in a list the badge hangs out into the gap before the name, as the letters of code and PDF files
                    // fill the whole icon there
                    let small = side <= file_icons::SMALL;
                    let corner = (side as f32 * if small { 0.56 } else { 0.46 }).round() as u32;
                    let out = if small { [side / 3, side / 9] } else if side < 256 { [side / 10, side / 16] } else { [0, 0] };
                    if let Some(b) = badge.and_then(|b| file_icons::picture(pack, b, corner)).and_then(|svg| file_icons::render_svg(svg, corner)) {
                        img = file_icons::add_badge(&img, &b, out.map(|n| n as usize));
                    }
                    Slot::Ready(self.ctx.load_texture(&key, img, egui::TextureOptions::LINEAR))
                }
                None => {
                    log::warn!("couldn't draw the icon {id}");
                    Slot::Failed
                }
            };
            self.icons.insert(key.clone(), slot);
        }
        if let Some(Slot::Ready(tex)) = self.icons.get(&key) {
            let tint = if target.dim { Color32::from_white_alpha(130) } else { Color32::WHITE };
            // a larger one is drawn from 256 pixels, stretched
            let at = if side < 256 { self.on_pixels(ui, rect, &key) } else { rect };
            ui.painter().image(tex.id(), at, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), tint);
            if let Some(label) = label {
                // above the badge
                let rect = if badge.is_some() { rect.translate(vec2(0.0, -0.18 * rect.height())) } else { rect };
                file_icons::paint_label(ui.painter(), rect, label, Color32::from_rgb(0x5f, 0x6d, 0x82), target.dim);
            }
        } else {
            file_icons::paint_font_art(ui.painter(), rect, &Art::Page { color: Color32::GRAY, label: None }, target.dim);
        }
    }

    /// The window a password prompt should belong to.
    fn owner_window(&self) -> isize {
        #[cfg(windows)]
        {
            shell::main_hwnd().0 as isize
        }
        #[cfg(not(windows))]
        {
            0
        }
    }

    /// This PC, which has no path: Windows's own icon when Windows icons are in use, or the chosen pack's.
    fn draw_this_pc(&mut self, ui: &Ui, rect: Rect) {
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        #[cfg(windows)]
        if (self.settings.pack() == "system" || self.settings.system_places) && !prefers_bundled_icons() {
            let px = icon_px(ui, rect);
            let key = format!("kf:This PC|{px}"); // i18n-ignore: icon cache key
            let id = windows::Win32::UI::Shell::FOLDERID_ComputerFolder;
            if let Some(tex) = self.tex(&key, || ImgReq::KnownFolder { key: key.clone(), id, px }) {
                ui.painter().image(tex, self.on_pixels(ui, rect, &key), uv, Color32::WHITE);
                return;
            }
        }
        let pack = self.settings.pack().to_string();
        if let Some(tex) = self.pack_tex(&pack, "thispc") {
            ui.painter().image(tex, rect, uv, Color32::WHITE);
            return;
        }
        let place = Some("This PC"); // i18n-ignore: place name compared as a key
        self.draw_builtin(ui, rect, &IconFor { kind: Kind::Folder, ext: "", name: "", place, drive: None, is_root: false, is_system: false, cloud: None, dim: false, named_folders: false, badge: false });
    }

    fn draw_icon(&mut self, ui: &Ui, rect: Rect, path: &Path, ext: &str, is_dir: bool, attrs: u32) {

        let dim = attrs & fsx::A_HIDDEN != 0;
        let tint = if dim { Color32::from_white_alpha(130) } else { Color32::WHITE };
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        let place = if is_dir { self.place_of(path).map(|p| (p.name.clone(), p.kf)) } else { None };
        let is_root = is_dir && path.parent().is_none();
        // a server's place is like a drive on the network, though the system knows nothing of it
        let server = is_dir && fsx::is_remote(path) && crate::remote::place_name(path).is_some();
        let drive = if server { Some(DriveKind::Network) } else if is_dir { self.drives.iter().find(|d| fsx::same_path(&d.root, path)).map(|d| d.kind) } else { None };
        let is_drive = is_root || drive.is_some();
        let cloud = if is_dir { self.clouds.iter().find(|c| fsx::same_path(&c.path, path)).map(|c| c.provider.clone()) } else { None };
        let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
        let place_name = place.as_ref().map(|p| p.0.clone());

        let kind = kind_of(ext, is_dir);
        // what stands in for a Windows icon that's still on its way has none
        let badge = (self.settings.pack() != "system" || self.fills_gap(ext, is_dir)) && match self.settings.badges.as_str() {
            "never" => false,
            "rest" => !self.in_hand,
            "large" => self.settings.view == View::Icons,
            _ => true,
        };
        let target = IconFor { kind, ext, name: &name, place: place_name.as_deref(), drive, is_root, is_system: is_dir && is_system_root(path), cloud: cloud.as_deref(), dim, named_folders: self.settings.named_folders && self.settings.pack() != "system", badge };

        if server && self.settings.pack() == "system" {
            self.draw_builtin(ui, rect, &target);
            return;
        }
        // with a pack of its own, Windows's icon can stay where it says something the pack can't: what's part of the
        // system, and files that bring an icon or have an app that does
        let system = !server && !prefers_bundled_icons() && self.settings.system_places && (place.is_some() || is_drive || cloud.is_some());
        if !system && self.draw_own_icon(ui, rect, path, ext, is_dir, attrs, tint) {
            return;
        }
        match if system { "system".to_string() } else { self.settings.pack().to_string() }.as_str() {
            "system" => {}
            "flat" | file_icons::SHEETS_PACK | "phosphor" => {
                self.draw_builtin(ui, rect, &target);
                return;
            }
            pack => {
                let mut names: Vec<String> = Vec::new();
                if let Some((n, _)) = &place {
                    names.push(n.to_lowercase());
                }
                if is_drive {
                    names.push("drive".into());
                }
                if is_dir {
                    names.push("folder".into());
                } else {
                    if !ext.is_empty() {
                        names.push(ext.to_string());
                        names.extend(file_icons::stand_in(ext).map(String::from));
                    }
                    names.push(format!("{kind:?}").to_lowercase());
                    names.push("file".into());
                }
                for n in names {
                    if let Some(id) = self.pack_tex(pack, &n) {
                        ui.painter().image(id, rect, uv, tint);
                        return;
                    }
                }
            }
        }
        // with the Windows icons, folders with a well-known name can have the icon one of Daleris's packs has for them
        if is_dir && place.is_none() && cloud.is_none() && !is_drive && self.names_folder(&name) {
            let pack = self.settings.folder_pack.clone();
            self.draw_from(ui, rect, &IconFor { named_folders: true, badge: false, ..target }, &pack);
            return;
        }
        // Only Windows has system icons to ask for; a custom pack's gaps get the built-in ones.
        if prefers_bundled_icons() {
            self.draw_builtin(ui, rect, &target);
            return;
        }
        if self.fills_gap(ext, is_dir) {
            self.draw_builtin(ui, rect, &target);
            return;
        }
        // the size it's drawn at, in pixels, so Windows's icon is fetched for it rather than stretched
        let px = icon_px(ui, rect);
        // Known folders use the icon Explorer shows (their shell identity), not the disk folder's.
        let (key, req) = match place.filter(|_| !fsx::is_network_path(path)) {
            Some((name, kf)) => {
                let key = format!("kf:{name}|{px}");
                (key.clone(), ImgReq::KnownFolder { key, id: kf, px })
            }
            None => self.icon_key(path, ext, is_dir, attrs, px),
        };
        if let Some(id) = self.tex(&key, || req) {
            ui.painter().image(id, self.on_pixels(ui, rect, &key), uv, tint);
        } else {
            self.draw_builtin(ui, rect, &target);
        }
    }

    /// Draws the icon a file brings itself or has from its app, if there's one and it's wanted over the pack's.
    fn draw_own_icon(&mut self, ui: &Ui, rect: Rect, path: &Path, ext: &str, is_dir: bool, attrs: u32, tint: Color32) -> bool {
        if is_dir || ext.is_empty() || prefers_bundled_icons() || self.settings.pack() == "system" || self.settings.file_icons == policy::FILE_ICONS[0] {
            return false;
        }
        let px = icon_px(ui, rect);
        let there = attrs & (fsx::A_RECALL_ON_DATA | fsx::A_OFFLINE) == 0 && !fsx::is_remote(path) && !crate::archive::is_inside(path);
        let (key, path, by_app) = if PER_FILE_ICON.contains(&ext) {
            if !there {
                return false;
            }
            let p = path.to_string_lossy().into_owned();
            (format!("own:{}|{px}", p.to_lowercase()), p, false)
        } else if self.settings.file_icons == policy::FILE_ICONS[2] {
            (format!("app:{ext}|{px}"), format!("x.{ext}"), true)
        } else {
            return false;
        };
        let Some(id) = self.tex(&key, || ImgReq::Own { key: key.clone(), path, by_app, px }) else { return false };
        ui.painter().image(id, self.on_pixels(ui, rect, &key), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), tint);
        true
    }

    /// Where to draw a loaded icon: at its own size in pixels, in the middle of `rect`, on whole pixels, so it's never
    /// resampled, as Explorer draws them.
    fn on_pixels(&self, ui: &Ui, rect: Rect, key: &str) -> Rect {
        let Some(Slot::Ready(t)) = self.icons.get(key) else { return rect };
        let ppp = ui.ctx().pixels_per_point();
        let size = vec2(t.size()[0] as f32, t.size()[1] as f32) / ppp;
        let min = rect.center() - size / 2.0;
        Rect::from_min_size(pos2((min.x * ppp).round() / ppp, (min.y * ppp).round() / ppp), size)
    }

    /// Whether a file gets Daleris's icon although the Windows icons are in use, as Windows doesn't know its type.
    fn fills_gap(&self, ext: &str, is_dir: bool) -> bool {
        !is_dir && self.settings.gap_pack().is_some() && self.nobody_knows.contains(ext)
    }

    /// Whether a folder of this name has an icon from one of Daleris's packs, among the Windows icons.
    fn names_folder(&self, name: &str) -> bool {
        let pack = &self.settings.folder_pack;
        self.settings.pack() == "system" && *pack != policy::GAPS[0] && if pack == "phosphor" { phosphor_icons::knows_folder(name) } else { file_icons::knows_folder(name) }
    }

    fn draw_thumb(&mut self, ui: &Ui, rect: Rect, path: &Path, row_ext: &str, is_dir: bool, attrs: u32, mtime: u64) {
        let px = (rect.width().max(rect.height()) * ui.ctx().pixels_per_point()).round().clamp(32.0, 512.0) as i32;
        // zoomed, only in a few sizes, so not every step makes every picture again
        let px = if self.settings.zoom() == 1.0 { px } else { [64, 96, 128, 192, 256, 384].into_iter().find(|s| *s >= px).unwrap_or(512) };
        let online_only = attrs & (fsx::A_RECALL_ON_DATA | fsx::A_OFFLINE) != 0;
        let kind = kind_of(row_ext, is_dir);
        // the system knows nothing of what's in an archive or on a server, only of a kind of file
        if fsx::is_remote(path) || (!is_dir && crate::archive::is_inside(path)) {
            let side = rect.width().min(rect.height()) * 0.8;
            self.draw_icon(ui, Rect::from_center_size(rect.center(), vec2(side, side)), path, row_ext, is_dir, attrs);
            return;
        }
        let own_icons = self.settings.pack() != "system" || self.fills_gap(row_ext, is_dir);
        // with an icon pack, a picture or video only replaces its icon when it has a real preview
        let packed = own_icons && (online_only || !matches!(kind, Kind::Image | Kind::Video));
        let named = is_dir && path.file_name().is_some_and(|n| self.names_folder(&n.to_string_lossy().to_lowercase()));
        if packed || named || (is_dir && self.place_of(path).is_some()) {
            let side = rect.width().min(rect.height()) * 0.8;
            self.draw_icon(ui, Rect::from_center_size(rect.center(), vec2(side, side)), path, row_ext, is_dir, attrs);
            return;
        }
        let media = matches!(kind, Kind::Image | Kind::Video | Kind::Document | Kind::Folder | Kind::App) && !online_only;
        let key = if media { format!("t:{px}:{own_icons}:{}:{mtime}", path.to_string_lossy().to_lowercase()) } else { format!("t:{px}:e:{row_ext}:{is_dir}") };
        let p = path.to_path_buf();
        let k2 = key.clone();
        match self.tex(&key, || ImgReq::Thumb { key: k2, path: p, size: px, icon_only: !media, preview_only: own_icons, never_larger: false }) {
            Some(id) => {
                let size = match self.icons.get(&key) {
                    Some(Slot::Ready(t)) => t.size_vec2() / ui.ctx().pixels_per_point(),
                    _ => rect.size(),
                };
                let solid = matches!(kind, Kind::Image | Kind::Video | Kind::Document) && self.solid_thumbs.contains(&key);
                draw_picture(ui, fit_rect(rect, size), id, kind, solid);
            }
            None => {
                // the same size as icons that never ask for a preview, when a pack draws both
                let scale = if own_icons { 0.8 } else { 0.6 };
                let r = Rect::from_center_size(rect.center(), vec2(1.0, 1.0) * rect.width().min(rect.height()) * scale);
                self.draw_icon(ui, r, path, row_ext, is_dir, attrs);
            }
        }
    }

    /// The picture of a file in the preview pane: as wide as `room` is, and as high as it is itself, but no higher than
    /// `room`. Gives back its place, or without one whether it's still to come.
    fn draw_large(&mut self, ui: &Ui, room: Rect, path: &Path, e: &Entry) -> Result<Rect, bool> {
        /// In pixels. In steps, so that making the pane wider doesn't make each picture anew all the time.
        const STEPS: [i32; 10] = [256, 320, 400, 512, 640, 800, 1000, 1280, 1600, 2048];
        let kind = kind_of(e.ext(), e.is_dir);
        let own_icons = self.settings.pack() != "system" || self.fills_gap(e.ext(), e.is_dir);
        let has_one = matches!(kind, Kind::Image | Kind::Video) || (kind == Kind::Document && !own_icons) || (cfg!(not(windows)) && e.ext() == "pdf");
        if !has_one || e.attrs & (fsx::A_RECALL_ON_DATA | fsx::A_OFFLINE) != 0 || fsx::is_remote(path) || crate::archive::is_inside(path) {
            return Err(false);
        }
        let ppp = ui.ctx().pixels_per_point();
        let place = |size: egui::Vec2| {
            let r = fit_rect(room, size);
            Rect::from_min_size(pos2(r.left(), room.top()), r.size())
        };
        let name = path.to_string_lossy().to_lowercase();
        let key = |px: i32| format!("t:{px}:large:{own_icons}:{name}:{}", e.mtime);
        // how high it is only shows once it's there
        let side = self.preview.picture.map_or(room.width(), |s| place(s).size().max_elem()) * ppp;
        let px = STEPS.into_iter().find(|s| *s as f32 >= side - 1.0).unwrap_or(2048);
        let k = key(px);
        self.tex(&k, || ImgReq::Thumb { key: k.clone(), path: path.to_path_buf(), size: px, icon_only: false, preview_only: own_icons, never_larger: true });
        // one of another size will do until it's there
        let there = std::iter::once(px).chain(STEPS.into_iter().rev()).map(key).find(|k| matches!(self.icons.get(k), Some(Slot::Ready(_))));
        let Some(there) = there else { return Err(!matches!(self.icons.get(&k), Some(Slot::Failed))) };
        let solid = self.solid_thumbs.contains(&there);
        let Some(Slot::Ready(t)) = self.icons.get(&there) else { return Err(false) };
        if !solid && kind != Kind::Image {
            return Err(false);
        }
        let r = place(t.size_vec2() / ppp);
        if self.preview.picture != Some(t.size_vec2() / ppp) {
            self.preview.picture = Some(t.size_vec2() / ppp);
            // it may be wanted in another size now
            ui.ctx().request_repaint();
        }
        draw_picture(ui, r, t.id(), kind, solid);
        Ok(r)
    }
}

/// The picture of a file at `r`. `solid`: it's one, and not an icon.
fn draw_picture(ui: &Ui, r: Rect, id: egui::TextureId, kind: Kind, solid: bool) {
    // photos have round corners in Daleris's own look, pages stay pages
    let corner = if own() && solid && kind != Kind::Document { 8 } else { 0 };
    if solid && corner == 0 {
        preview_edge(ui.painter(), r);
    }
    let all = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    if corner > 0 {
        ui.painter().add(egui::epaint::RectShape::filled(r, CornerRadius::same(corner), Color32::WHITE).with_texture(id, all));
        ui.painter().rect_stroke(r, CornerRadius::same(corner), Stroke::new(1.0_f32, TEXT().gamma_multiply(0.1)), StrokeKind::Inside);
    } else {
        ui.painter().image(id, r, all, Color32::WHITE);
    }
}

/// Whether a picture reaches into all four of its corners. Windows hands out previews and icons alike, and only a preview does.
fn fills_its_corners(w: usize, h: usize, rgba: &[u8]) -> bool {
    w > 0 && h > 0 && [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)].iter().all(|(x, y)| rgba.get((y * w + x) * 4 + 3) == Some(&255))
}

/// Under a preview: a shadow as in File Explorer, so a white page on a white window is still seen to be there. A shadow
/// doesn't show on a dark window, which has a light line around a black picture instead.
fn preview_edge(p: &egui::Painter, r: Rect) {
    let dark = pal().dark;
    let (offset, blur, alpha) = if dark { ([0, 1], 4, 120) } else { ([1, 2], 5, 90) };
    p.add(egui::epaint::Shadow { offset, blur, spread: 0, color: Color32::from_black_alpha(alpha) }.as_shape(r, CornerRadius::ZERO));
    let line = if dark { Color32::from_white_alpha(38) } else { Color32::from_black_alpha(24) };
    p.rect_stroke(r, CornerRadius::ZERO, Stroke::new(1.0 / p.pixels_per_point(), line), StrokeKind::Outside);
}

/// Fit an image into `area`, keeping aspect ratio; small images are not blown up past 2x.
fn fit_rect(area: Rect, img: egui::Vec2) -> Rect {
    if img.x <= 0.0 || img.y <= 0.0 {
        return area;
    }
    let s = (area.width() / img.x).min(area.height() / img.y).min(2.0);
    Rect::from_center_size(area.center(), img * s)
}

/// Cloud status glyphs as Explorer shows them: cloud = online-only,
/// green outline check = available locally, solid green check = always keep on device.
fn cloud_badge(p: &egui::Painter, c: egui::Pos2, st: Cloud) {
    match st {
        Cloud::None => {}
        Cloud::OnlineOnly => {
            p.text(c, Align2::CENTER_CENTER, ic(I_CLOUD), icon_font(14.0), CLOUD_BLUE());
        }
        Cloud::Local | Cloud::AlwaysLocal => {
            let r = 6.5;
            if st == Cloud::AlwaysLocal {
                p.circle_filled(c, r, GREEN());
            } else {
                p.circle_stroke(c, r - 0.5, Stroke::new(1.4_f32, GREEN()));
            }
            let col = if st == Cloud::AlwaysLocal { Color32::WHITE } else { GREEN() };
            p.line_segment([c + vec2(-3.0, 0.2), c + vec2(-0.8, 2.4)], Stroke::new(1.5_f32, col));
            p.line_segment([c + vec2(-0.8, 2.4), c + vec2(3.2, -2.2)], Stroke::new(1.5_f32, col));
        }
    }
}

fn cloud_text(st: Cloud) -> &'static str {
    match st {
        Cloud::None => "",
        Cloud::OnlineOnly => tr("Available when online"),
        Cloud::Local => tr("Available on this device"),
        Cloud::AlwaysLocal => tr("Always available on this device"),
    }
}

/// Width of a single line of text.
fn text_w(ui: &Ui, text: &str, size: f32) -> f32 {
    ui.fonts_mut(|f| f.layout_no_wrap(text.to_string(), FontId::proportional(size), Color32::WHITE).size().x)
}

fn truncated(ui: &Ui, text: &str, font: FontId, color: Color32, width: f32) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), font, color);
    job.wrap = egui::text::TextWrapping { max_width: width.max(1.0), max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    ui.fonts_mut(|f| f.layout_job(job))
}

/// Text on as many lines as it needs at this width, and no more than `rows`.
fn wrapped(painter: &egui::Painter, text: String, font: FontId, color: Color32, width: f32, rows: usize) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple(text, font, color, width);
    job.wrap.max_rows = rows;
    painter.layout_job(job)
}

/// A label over everything else at `at`, on more lines when it's long, and moved so that all of it is in the window.
/// Gives back where it is.
fn tip_box(painter: &egui::Painter, text: String, font: FontId, color: Color32, at: egui::Pos2, fill: Color32) -> Rect {
    let room = painter.ctx().content_rect().shrink(4.0);
    let g = wrapped(painter, text, font, color, (room.width() - 16.0).min(360.0), 6);
    let size = g.size() + vec2(16.0, 10.0);
    let r = Rect::from_min_size(at.min(room.max - size).max(room.min), size);
    if own() && fill == RAISED() {
        painter.add(painter.ctx().global_style().visuals.popup_shadow.as_shape(r, CornerRadius::same(R_BUTTON())));
    }
    painter.rect_filled(r, CornerRadius::same(R_BUTTON()), fill);
    painter.galley(r.min + vec2(8.0, 5.0), g, color);
    r
}

/// The line around what has the keyboard. Only keys give it to something that isn't a field to write in, so it shows once
/// those are used.
fn focus_ring(ui: &Ui, at: Rect, corner: u8, resp: &Response) {
    if resp.has_focus() {
        ui.painter().rect_stroke(at, CornerRadius::same(corner), Stroke::new(2.0_f32, ACCENT()), StrokeKind::Inside);
    }
}

/// The keys that go up and down the list are its own, also after Tab went to a button: that gives the keyboard up. Not a
/// field that's written in, nor anything while a menu is open.
fn list_takes_keys(ctx: &egui::Context) {
    const KEYS: [Key; 6] = [Key::ArrowDown, Key::ArrowUp, Key::PageDown, Key::PageUp, Key::Home, Key::End];
    let for_it = |e: &egui::Event| matches!(e, egui::Event::Key { key, pressed: true, modifiers, .. } if KEYS.contains(key) && !modifiers.alt && !modifiers.command);
    if ctx.input(|i| i.events.iter().any(for_it)) && !ctx.text_edit_focused() && !egui::Popup::is_any_open(ctx) {
        ctx.memory_mut(|m| if let Some(f) = m.focused() { m.surrender_focus(f) });
    }
}

/// Name with matched search terms highlighted.
fn highlighted(ui: &Ui, text: &str, terms: &[String], width: f32, size: f32) -> Arc<egui::Galley> {
    let lower = text.to_lowercase();
    let mut marks = vec![false; text.len()];
    if lower.len() == text.len() {
        for t in terms.iter().filter(|t| !t.is_empty()) {
            let mut from = 0;
            while let Some(p) = lower[from..].find(t.as_str()) {
                let s = from + p;
                marks[s..s + t.len()].iter_mut().for_each(|m| *m = true);
                from = s + t.len();
            }
        }
    }
    let normal = egui::TextFormat { font_id: FontId::proportional(size), color: TEXT(), ..Default::default() };
    let hi = egui::TextFormat { font_id: FontId::proportional(size), color: if own() { ACCENT() } else if pal().dark { Color32::from_rgb(0xff, 0xd3, 0x6b) } else { Color32::from_rgb(0xb3, 0x6b, 0x00) }, ..Default::default() };
    let mut job = egui::text::LayoutJob::default();
    let mut start = 0;
    let mut cur = marks.first().copied().unwrap_or(false);
    for (i, _) in text.char_indices() {
        let m = marks[i];
        if m != cur {
            job.append(&text[start..i], 0.0, if cur { hi.clone() } else { normal.clone() });
            start = i;
            cur = m;
        }
    }
    job.append(&text[start..], 0.0, if cur { hi } else { normal });
    job.wrap = egui::text::TextWrapping { max_width: width.max(1.0), max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    ui.fonts_mut(|f| f.layout_job(job))
}

fn icon_button(ui: &mut Ui, glyph: &'static str, tip: &str, enabled: bool) -> Response {
    icon_button_sized(ui, glyph, vec2(32.0, 30.0), tip, enabled)
}

fn icon_button_sized(ui: &mut Ui, glyph: &'static str, size: egui::Vec2, tip: &str, enabled: bool) -> Response {
    icon_button_in(ui, glyph, size, tip, enabled, false)
}

/// An icon button, in the ribbon bar with a part of its icon in colour.
fn icon_button_in(ui: &mut Ui, glyph: &'static str, size: egui::Vec2, tip: &str, enabled: bool, ribbon: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, if enabled { Sense::click() } else { Sense::hover() });
    // named by its tooltip for a screen reader
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, tip));
    if enabled && resp.hovered() {
        // of another size only those in the title bar are, which lie on the ground
        ui.painter().rect_filled(rect, CornerRadius::same(R_BUTTON()), if size.y == 30.0 || ribbon { HOVER() } else { GROUND_HOVER() });
    }
    let col = if enabled { TEXT() } else { OFF() };
    live::on(&resp, || {
        if ribbon {
            command(ui.painter(), rect.center(), glyph, 15.0, col, enabled);
        } else {
            sign(ui.painter(), rect.center(), glyph, 15.0, col);
        }
    });
    focus_ring(ui, rect, R_BUTTON(), &resp);
    resp.on_hover_text(tip)
}

fn menu_item(ui: &mut Ui, glyph: &'static str, label: &str, shortcut: &str) -> bool {
    let clicked = menu_row(ui, glyph, label, shortcut, true, None).clicked();
    if clicked {
        ui.close();
    }
    clicked
}

/// A line of a menu with a menu of its own beside it.
fn submenu(ui: &mut Ui, glyph: &'static str, label: &str, add: impl FnOnce(&mut Ui)) {
    // what's open is known by the line, which has its id before it's drawn
    let id = egui::containers::menu::SubMenu::id_from_widget_id(ui.next_auto_id());
    let open = egui::containers::menu::MenuState::from_ui(ui, |s, _| s.open_item == Some(id));
    let r = menu_row(ui, glyph, label, "", true, Some(open));
    glass::submenu(ui, &r, add);
}

/// A line of a menu: an icon, what it does and its keys, or with `sub` the arrow to another menu, which is open or not.
fn menu_row(ui: &mut Ui, glyph: &'static str, label: &str, shortcut: &str, enabled: bool, sub: Option<bool>) -> Response {
    let shortcut = if sub.is_some() { "" } else { shortcut };
    // the menu is measured before it's shown, and is as wide as its longest line
    let need = 32.0 + text_w(ui, label, 13.5) + if sub.is_some() { 34.0 } else if shortcut.is_empty() { 14.0 } else { 34.0 + text_w(ui, shortcut, 12.0) };
    let w = if ui.is_sizing_pass() { need.max(140.0) } else { ui.available_width().max(need) };
    let (rect, resp) = ui.allocate_exact_size(vec2(w, by_look(28.0, 32.0)), if enabled { Sense::click() } else { Sense::hover() });
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
    if enabled && (resp.hovered() || resp.has_focus() || sub == Some(true)) {
        ui.painter().rect_filled(rect, CornerRadius::same(R_ROW()), glass::hover());
    }
    live::on(&resp, || command(ui.painter(), rect.left_center() + vec2(14.0, 0.0), glyph, 14.0, if enabled { DIM() } else { OFF() }, enabled));
    ui.painter().text(rect.left_center() + vec2(32.0, 0.0), Align2::LEFT_CENTER, label, FontId::proportional(13.5), if enabled { TEXT() } else { OFF() });
    if !shortcut.is_empty() {
        ui.painter().text(rect.right_center() - vec2(10.0, 0.0), Align2::RIGHT_CENTER, shortcut, FontId::proportional(12.0), FAINT());
    }
    if sub.is_some() {
        live::on_part(&resp, "arrow", || letter(ui.painter(), rect.right_center() - vec2(12.0, 0.0), I_CHEV_R, 10.0, DIM()));
    }
    resp
}

// ====================================================================== frame

impl App {
    /// Brings a tab that's drawn up to date: its order, and what its search found.
    fn tend(&mut self, ctx: &egui::Context, t: &mut Tab) {
        // a big folder still coming in isn't sorted again for every batch
        if t.dirty && t.loading && !t.refreshing && t.entries.len() >= BIG_FOLDER && t.last_rebuild.elapsed() < Duration::from_millis(400) {
            ctx.request_repaint_after(Duration::from_millis(100));
        } else if t.dirty {
            t.dirty = false;
            self.rebuild_view(t);
        }
        if let Some(s) = &mut t.search {
            let changed = s.pump();
            if changed {
                s.leave_out_gone();
                t.sel_info = (t.sel.len(), 0);
            }
            let busy = s.busy();
            if busy {
                ctx.request_repaint_after(Duration::from_millis(60));
            }
            // one folder keeps the order it's listed in; many rows only once they're all there
            if changed && s.index.skip.shallow && (!busy || s.results.len() < 1000) {
                self.sort_search(t);
            }
        }
    }

    fn frame(&mut self, root: &mut Ui) {
        let ctx = &root.ctx().clone();
        let frame_start = Instant::now();
        self.pump();
        self.poll_late_icons();
        self.follow_windows_theme(ctx);
        self.sync_settings(ctx);
        self.settings.enforce(&policy::current());
        self.keys = self.settings.keys_now(&policy::current(), true);
        self.follow_language();
        self.explorer_tick(ctx);
        #[cfg(windows)]
        self.ready_window(ctx);
        if !self.drives.is_empty() || self.started.elapsed() > Duration::from_secs(3) {
            if let Some(id) = self.first_search.take() {
                self.apply(Act::OpenSearch(id, false));
            }
        }
        self.intro_drive(ctx);
        self.intro_ground(ctx);
        self.remember_stay();
        let other = self.other_pane(ctx);
        let mut t = std::mem::replace(&mut self.tabs[self.active], Tab::new(0, Loc::ThisPc));
        // Settings changes every other tab; this one is out of the list while it's drawn, so it catches up here
        self.follow_subfolder_setting(&mut t);

        // folder sizes came in: re-sort (when sorted by size, at most every half second) and update the selection total
        let sizes = self.sizer.take_changed();
        if sizes {
            if t.sort == SortKey::Size && self.size_resort.elapsed() > Duration::from_millis(500) {
                self.size_resort = Instant::now();
                t.order_for = None;
                t.dirty = true;
            } else if t.sort == SortKey::Size {
                self.sizer.mark_changed();
                ctx.request_repaint_after(Duration::from_millis(500));
            }
            self.update_sel_info(&mut t);
        }
        self.tend(ctx, &mut t);
        if let Some(id) = other {
            self.with_tab(id, |app, o| {
                app.follow_subfolder_setting(o);
                if sizes && o.sort == SortKey::Size {
                    o.order_for = None;
                    o.dirty = true;
                }
                app.tend(ctx, o);
            });
        }

        self.tend_git(ctx, &t, other);
        self.rename_on_slow_click(ctx, &mut t);
        self.keyboard(ctx, &mut t);
        #[cfg(windows)]
        self.drag_out_of_window(ctx);
        self.dropped_files(ctx, &t);
        let in_settings = t.loc == Loc::Settings;
        let in_downloads = t.loc == Loc::Downloads;
        // Daleris's own look: what the front sheet looks like is only known once everything on it was drawn
        let sheet = own().then(|| shapes::ground(root));
        let window = root.max_rect();
        let (strip_end, bars_end);
        // how much of the preview is there
        let mut preview = 0.0;
        // what the front sheet has below the list
        let mut foot = None;
        // A picker is a dialog: what's for managing files or the window it doesn't need.
        if self.picker.is_some() {
            self.picker_top(root, &mut t);
            (strip_end, bars_end) = (window.top() + shapes::GAP, root.available_rect_before_wrap().top());
            self.front_tab = None;
            foot = Some(self.picker_bar(root, &mut t)).filter(|_| own());
            self.sidebar(root, &t);
            chrome::edge_line(root, chrome::Edge::Left);
        } else {
            self.tab_bar(root, &mut t);
            strip_end = root.available_rect_before_wrap().top();
            self.toolbar(root, &mut t);
            chrome::edge_line(root, chrome::Edge::Above);
            if !in_settings {
                self.command_bar(root, &mut t);
                chrome::edge_line(root, chrome::Edge::Above);
            }
            bars_end = root.available_rect_before_wrap().top();
            // Settings has the window to itself: its own list of pages is where the sidebar is
            if !in_settings {
                self.status_bar(root, &t);
            } else if own() {
                // the sheets end where they always do
                egui::Panel::bottom("status").exact_size(32.0).frame(egui::Frame::NONE).show_separator_line(false).show(root, |_| {});
            }
            if std::mem::take(&mut self.net_deep_asked) {
                t.net_deep_for = t.dir().map(Path::to_path_buf);
                self.query_changed(&mut t);
            }
            if !in_settings {
                self.sidebar(root, &t);
                chrome::edge_line(root, chrome::Edge::Left);
            } else if own() {
                self.settings_nav(root, &mut t);
            }
            // two lists and a preview beside them need the room, and one list some of it. The setting stays as it is
            let left = root.available_width() - 280.0;
            let room = if other.is_none() { left >= LIST_LEAST } else { ctx.content_rect().width() >= 1000.0 };
            let shown = self.settings.show_preview && !t.loc.is_page() && room;
            // by the tab, so that going to another one moves nothing
            let there = if own() { crate::motion::part(ctx, egui::Id::unique(("preview-there", t.id)), shown, crate::motion::SHEET) } else { f32::from(u8::from(shown)) };
            (self.list_settles, preview) = (0.0, there);
            if there > 0.0 {
                self.preview_panel(root, &t, there, shown);
                chrome::edge_line(root, chrome::Edge::Right);
            }
            self.shelf_ui(root, &t, preview);
        }
        let mut list = root.available_rect_before_wrap();
        let mut frame = egui::Frame::new().fill(BACK());
        if own() {
            // the sheets beside it have their half of the room between them
            list.min.x += if in_settings { 0.0 } else { shapes::GAP / 2.0 };
            list.max.x -= shapes::GAP / 2.0 * preview;
            (list.min.x, list.max.x) = (list.left().max(window.left() + shapes::GAP), list.right().min(window.right() - shapes::GAP));
            let left = (list.left() - root.available_rect_before_wrap().left()) as i8;
            let right = (root.available_rect_before_wrap().right() - list.right()) as i8;
            // what scrolls ends above the round corners
            frame = egui::Frame::new().inner_margin(egui::Margin { left, right, top: 0, bottom: if foot.is_some() { 0 } else { 3 } });
        }
        self.list_area = list;
        self.front_pane = None;
        egui::CentralPanel::default().frame(frame).show(root, |ui| {
            if in_settings && own() {
                self.settings_body(ui, &mut t);
            } else if in_settings {
                self.settings_ui(ui, &mut t);
            } else if in_downloads {
                self.downloads_ui(ui, &mut t);
            } else if t.loc == Loc::Duplicates {
                self.duplicates_ui(ui, &mut t);
            } else if let Some(id) = other {
                self.with_tab(id, |app, o| app.panes_ui(ui, &mut t, o));
            } else {
                self.list_ui(ui, &mut t);
            }
        });
        if let Some(at) = sheet {
            let bars = Rect::from_min_max(pos2(window.left() + shapes::GAP, strip_end), pos2(window.right() - shapes::GAP, bars_end));
            root.painter().set(at, shapes::front(ctx.pixels_per_point(), TOP(), self.front_tab, bars, self.front_pane.unwrap_or(list), foot));
        }
        self.git_own_tend();
        self.filter_panel(ctx, &mut t);
        if self.picker.is_none() {
            if self.intro.is_none() {
                self.resize_grips(ctx, ctx.content_rect(), 1.0);
            }
        }
        self.quick_look_ui(ctx, &t);
        self.popup_ui(ctx);
        self.activity_panel(ctx);
        self.look_for_saved();
        self.place_dialog(ctx);
        self.server_ask_dialog(ctx);
        self.put_back_dialog(ctx);
        self.props_window(ctx, &t);
        self.drag_overlay(ctx);
        self.toast_overlay(ctx);
        self.update_notice(ctx);
        self.delete_check(ctx);
        self.rename_many_dialog(ctx);
        self.reset_dialog(ctx);
        self.compress_dialog(ctx);
        self.password_dialog(ctx);
        self.downloads_dialogs(ctx);
        self.git_dialogs(ctx);

        self.tabs[self.active] = t;
        for a in std::mem::take(&mut self.acts) {
            self.apply(a);
        }
        if self.active >= self.tabs.len() {
            self.active = self.tabs.len() - 1;
        }
        self.intro_around(ctx);
        self.tend_duplicates();
        self.follow_logo(ctx);
        let s = &self.settings;
        if s.menus_match() { glass::set(s.clear(), 100) } else { glass::set(s.menu_clear, s.menu_blur) }
        set_two_colours(self.settings.ribbon_colours);
        self.look_for_openers();
        // the file dialog writes down what other programs save, too
        crate::history::keep(self.settings.history && (self.writes_settings() || (self.picker.is_some() && self.shot.is_none())));
        self.auto_update_on.store(self.settings.auto_update, Ordering::Relaxed);
        let title = self.picker.as_ref().map_or_else(|| format!("{} - {}", self.tabs[self.active].loc.title(), daleris_integration::app::NAME), Picker::window_title); // i18n-ignore: the place's name (translated) and the app's name, alike in every language
        if title != self.window_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.window_title = title;
        }

        self.screenshot(ctx);
        // A page at rest is left alone: drawing it takes a slow PC longer than one would think. What changes by itself
        // is looked for while drawing, though, on most pages of Settings too, and the others are told by what looks after
        // it. The window kept ready for Win + E draws nothing till it's shown.
        if !waits_for_win_e() {
            let t = &self.tabs[self.active];
            let growing = t.growing.values().any(|g| g.last.elapsed() < Duration::from_secs(10));
            let slow_drive = self.drive_wait.values().any(|w| w.elapsed() < DRIVE_SLOW);
            let moves = t.loc == Loc::Settings || slow_drive || t.loading || t.refreshing || t.error.is_some() || growing || !self.transfers.jobs.is_empty() || t.dir().is_some_and(fsx::is_network_path);
            let network = self.drives.iter().any(|d| d.kind == DriveKind::Network);
            ctx.request_repaint_after(Duration::from_secs(if moves { 2 } else if network { DRIVE_POLL.as_secs() } else { 60 }));
        } else {
            // only to notice it's no longer wanted, see `Ready::still_current`
            ctx.request_repaint_after(Duration::from_secs(60));
        }
        // whatever made this slow held up the whole window, so it's worth knowing about
        if frame_start.elapsed() > Duration::from_millis(500) && ctx.cumulative_pass_nr() > 2 {
            log::warn!("the window was stuck for {} ms", frame_start.elapsed().as_millis());
        }
        // test hook: a bug in the window's own code must not take the app with it
        if self.shot.as_ref().is_some_and(|s| s.frames == 90) && std::env::var("DALERIS_TEST_CRASH").as_deref() == Ok("frame") {
            panic!("test panic in a frame");
        }
    }
}

impl eframe::App for App {
    /// The window's own colour behind the panels: at a scale like 125% their edges fall between pixels, and the
    /// default, nearly black, showed through as a line under the ribbon bar.
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        pal().behind.to_normalized_gamma_f32()
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        #[cfg(windows)]
        if self.hwnd == 0 {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(RawWindowHandle::Win32(h)) = frame.window_handle().map(|h| h.as_raw()) {
                self.hwnd = h.hwnd.get();
                self.set_backdrop();
                shell::quiet_moves(self.hwnd, ui.ctx());
                self.icon_shown = None;
                if self.picker.is_none() {
                    shell::take_virtual_drops(self.hwnd);
                }
            }
        }
        // elsewhere the system has a word for each
        #[cfg(not(windows))]
        if let Some(w) = frame.winit_window().filter(|_| crate::theme::can_see_through()) {
            let clear = self.settings.clear() > 0;
            let look = (clear, clear && self.settings.window_frost);
            if self.behind != Some(look) {
                w.set_transparent(look.0);
                w.set_blur(look.1);
                self.behind = Some(look);
            }
        }
        let _ = frame;
        // Unwinding out of this would end at the window procedure, which Rust turns into an abort: the whole app gone,
        // with whatever was going on in it.
        let started = Instant::now();
        self.pace.frame(started);
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.frame(ui))).is_err() {
            self.recover_from_panic();
        }
        // a 240 Hz screen leaves about 4 ms for a frame: with DALERIS_LOG=debug, the ones that took longer say so
        let took = started.elapsed();
        self.pace.work.0 += took;
        self.pace.work.1 = self.pace.work.1.max(took);
        if took > Duration::from_millis(4) {
            log::debug!("slow frame: {took:?}");
        }
    }

    /// Test hook for screenshot runs: DALERIS_TEST_CLICK="right:x,y;move:x,y;click:x,y;double:x,y;wheel:x,y;zoom:x,y,1;back:x,y;forward:x,y" (logical
    /// points). Each step is sent through egui 20 frames after the previous one (first at frame 60), so a
    /// screenshot shows what real clicks do.
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        // once a frame, before it's made: in step with the screen
        #[cfg(windows)]
        shell::pace_frame(self.hwnd);
        if std::mem::take(&mut self.drag_left_window) {
            let pos = raw.events.iter().rev().find_map(|e| if let egui::Event::PointerMoved(p) = e { Some(*p) } else { None }).unwrap_or(egui::Pos2::ZERO);
            raw.events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() });
            raw.events.push(egui::Event::PointerGone);
        }
        self.test_input(raw);
        self.intro_wanted(raw.time.unwrap_or(0.0));
        if let Some(i) = &mut self.intro {
            i.frame_it(raw);
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // gone from the screen before saving, which can take a while when the settings folder is on a server
        let closing = Instant::now();
        #[cfg(windows)]
        shell::hide_window(self.hwnd);
        if let Some(p) = &mut self.picker {
            p.cancel_if_unanswered();
        }
        if self.jump_told.is_some() {
            crate::integration::clear_jump_folder();
        }
        self.leave_intro();
        self.git_own_done(true);
        self.end_git();
        Settings::saved();
        self.shelf.finish();
        self.see_not_saved();
        self.save_settings();
        Settings::saved();
        if let Some(updater) = &self.updater {
            updater.run_pending_on_exit();
        }
        log::info!("closed, saving took {} ms", closing.elapsed().as_millis());
        // a film that's open: its player ends before the program does
        self.quick_look = None;
        #[cfg(all(unix, not(target_os = "macos")))]
        crate::media::finish();
    }
}

impl App {
    fn test_input(&mut self, raw: &mut egui::RawInput) {
        let Some(shot) = &self.shot else { return };
        // what moves is always as far in the same frame
        raw.time = Some(f64::from(shot.frames) / 60.0);
        // a test window never has real focus; keyboard steps still have to reach the widgets
        raw.focused = true;
        let Ok(spec) = std::env::var("DALERIS_TEST_CLICK") else { return };
        let f = shot.frames;
        let gap = test_number("DALERIS_TEST_STEP_FRAMES", 20);
        let mut acts = Vec::new();
        for (i, step) in spec.split(';').enumerate() {
            let Some((kind, xy)) = step.split_once(':') else { continue };
            let due = f == 60 + gap * i as u32;
            // "key:Tab", "key:shift+Tab", "key:ctrl+shift+T", "key:alt+D", "text:abc", "nav:path", "newtab:path", "closetab:1", "tab:0"
            match kind {
                "key" => {
                    if due {
                        let (ctrl, name) = xy.strip_prefix("ctrl+").map_or((false, xy), |n| (true, n));
                        let (shift, name) = name.strip_prefix("shift+").map_or((false, name), |n| (true, n));
                        let (alt, name) = name.strip_prefix("alt+").map_or((false, name), |n| (true, n));
                        if let Some(key) = Key::from_name(name) {
                            let modifiers = egui::Modifiers { alt, shift, ctrl, command: ctrl, ..Default::default() };
                            // as the real window does: the keys of the clipboard have events of their own
                            match (ctrl && !shift && !alt, key) {
                                (true, Key::C) => raw.events.push(egui::Event::Copy),
                                (true, Key::X) => raw.events.push(egui::Event::Cut),
                                (true, Key::V) => raw.events.push(egui::Event::Paste(shell::clipboard_get_text().unwrap_or_default())),
                                _ => raw.events.extend([true, false].map(|pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers })),
                            }
                        }
                    }
                    continue;
                }
                // "paste:<file>": what's in a file, as if it was pasted
                "text" | "paste" | "nav" | "newtab" | "tab" | "closetab" | "cancel" | "place" => {
                    if due {
                        match kind {
                            "text" => raw.events.push(egui::Event::Text(xy.to_string())),
                            "paste" => raw.events.push(egui::Event::Paste(std::fs::read_to_string(xy).unwrap_or_default())),
                            "nav" => acts.push(Act::Navigate(if xy == "thispc" { Loc::ThisPc } else { Loc::Dir(PathBuf::from(xy)) })),
                            "newtab" => acts.push(Act::NavigateNewTab(Loc::Dir(PathBuf::from(xy)))),
                            "tab" => acts.push(Act::SwitchTab(xy.parse().unwrap_or(0))),
                            "cancel" => acts.push(Act::CancelLoad),
                            // the dialog for a network place, on a kind and with an address: "place:1,sftp://host"
                            "place" => self.add_place(Some(xy)),
                            _ => acts.push(Act::CloseTab(xy.parse().unwrap_or(0))),
                        }
                    }
                    continue;
                }
                _ => {}
            }
            let nums: Vec<f32> = xy.split(',').filter_map(|v| v.trim().parse().ok()).collect();
            if nums.len() < 2 {
                continue;
            }
            let pos = pos2(nums[0], nums[1]);
            let at = 60 + gap * i as u32;
            // "drag:x1,y1,x2,y2[,hold]": press at the first point, move in steps, wait `hold` frames, release at the second
            if kind == "drag" && nums.len() >= 4 {
                let to = pos2(nums[2], nums[3]);
                let hold = nums.get(4).map_or(0, |h| *h as u32);
                let button = egui::PointerButton::Primary;
                match f.wrapping_sub(at - 8) {
                    0 => raw.events.push(egui::Event::PointerMoved(pos)),
                    8 => raw.events.push(egui::Event::PointerButton { pos, button, pressed: true, modifiers: Default::default() }),
                    d @ 9..=14 => raw.events.push(egui::Event::PointerMoved(pos.lerp(to, (d - 8) as f32 / 6.0))),
                    d if (15..16 + hold).contains(&d) => raw.events.push(egui::Event::PointerMoved(to)),
                    d if d == 16 + hold => raw.events.push(egui::Event::PointerButton { pos: to, button, pressed: false, modifiers: Default::default() }),
                    _ => {}
                }
                continue;
            }
            if f == at - 15 || f == at - 8 {
                raw.events.push(egui::Event::PointerMoved(pos));
            }
            if f == at && kind == "ctrl_comma" {
                raw.events.push(egui::Event::Key { key: Key::Comma, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND });
            } else if f == at && kind == "wheel" {
                raw.events.push(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, -10_000_000.0), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel, modifiers: Default::default() });
            } else if f == at && kind == "zoom" {
                // "zoom:x,y,notches": Ctrl with the wheel
                let delta = vec2(0.0, nums.get(2).copied().unwrap_or(1.0));
                raw.events.push(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta, phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel, modifiers: egui::Modifiers::COMMAND });
            } else if f == at && kind != "move" {
                let (button, times) = match kind {
                    "right" => (egui::PointerButton::Secondary, 1),
                    "click" => (egui::PointerButton::Primary, 1),
                    // a mouse's side buttons
                    "back" => (egui::PointerButton::Extra1, 1),
                    "forward" => (egui::PointerButton::Extra2, 1),
                    _ => (egui::PointerButton::Primary, 2),
                };
                for _ in 0..times {
                    for pressed in [true, false] {
                        raw.events.push(egui::Event::PointerButton { pos, button, pressed, modifiers: Default::default() });
                    }
                }
            }
        }
        self.acts.extend(acts);
    }

    /// Test runs (screenshots, forced title bar) must never overwrite the person's settings.
    fn writes_settings(&self) -> bool {
        self.picker.is_none() && (self.shot.is_none() || test_real_settings()) && std::env::var_os("DALERIS_TEST_NATIVE_TITLE").is_none() && !waits_for_win_e()
    }

    /// The open tabs as written in the settings file (id 0 stands in for the active tab during a frame).
    fn tab_list(&self) -> Vec<PathBuf> {
        self.tabs
            .iter()
            .filter(|t| t.id != 0 && !self.intro.as_ref().is_some_and(|i| i.has(t.id)))
            .filter_map(|t| if t.loc == Loc::ThisPc { Some(PathBuf::from(THIS_PC_TAB)) } else { t.dir().map(|p| p.to_path_buf()) })
            .collect()
    }

    fn save_settings(&self) {
        if self.writes_settings() {
            let body = self.settings.body();
            let only_tabs = body == *self.saved_body.borrow();
            self.settings.save_soon(&self.tab_list(), only_tabs, &self.ctx);
            *self.saved_body.borrow_mut() = body;
        }
    }

    /// A change that couldn't be saved isn't: the next save and the end of the program try again. It's said once, until
    /// it worked in between.
    fn see_not_saved(&mut self) {
        let failed = NOT_SAVED.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
        if let Some((error, new)) = failed {
            self.saved_body.borrow_mut().clear();
            if new {
                self.toast(trf!("The settings couldn't be saved: {error}", error = error), true);
            }
        }
    }

    /// Every window shares one settings file: save when leaving a window, and pick up
    /// what another window changed when coming back, so a window never undoes those changes.
    /// Shows text in the language set, and tells the Ctrl + G watcher, which says things in it too. Cheap enough for
    /// every frame.
    fn follow_language(&mut self) {
        let lang = crate::i18n::Lang::from_setting(&self.settings.language);
        if self.language_shown != Some(lang) {
            crate::i18n::set(lang);
            crate::integration::set_language(lang.code());
            self.language_shown = Some(lang);
            self.ctx.request_repaint();
        }
    }

    /// The window's icon, and on Windows the person's shortcuts, follow the logo chosen, here or in another window.
    fn follow_logo(&mut self, ctx: &egui::Context) {
        set_logo(&self.settings.app_icon);
        // eframe puts its own in place during the first frames
        if self.picker.is_some() || self.icon_shown == Some(logo()) || ctx.cumulative_pass_nr() < 5 {
            return;
        }
        let changed = self.icon_shown.replace(logo()).is_some();
        #[cfg(windows)]
        {
            shell::set_window_icon(self.hwnd, logo());
            // an update or a new pin brings back the usual one, so the other is seen to at each start as well
            if self.writes_settings() && (changed || logo() != 0) {
                let which = logo();
                bg::spawn("shortcut-icons", move || shell::set_shortcut_icons(which));
            }
        }
        #[cfg(not(windows))]
        if changed {
            ctx.send_viewport_cmd(egui::ViewportCommand::Icon(Some(Arc::new(logo_icon()))));
        }
    }

    fn sync_settings(&mut self, ctx: &egui::Context) {
        self.see_not_saved();
        if policy::next_waits() {
            // under the policy so far, as the next one leaves out of the file what it fixes
            if self.settings.body() != *self.saved_body.borrow() {
                self.save_settings();
            }
            let settings = self.settings.under_next(policy::take_next);
            let body = settings.body();
            self.adopt(settings, body);
        }
        let focused = ctx.input(|i| i.viewport().focused).unwrap_or(true);
        if focused == self.was_focused {
            return;
        }
        self.was_focused = focused;
        if !self.writes_settings() {
            return;
        }
        if focused {
            self.read_settings();
        } else if self.settings.body() != *self.saved_body.borrow() {
            self.save_settings();
        }
    }

    fn read_settings(&self) {
        let was = self.saved_body.borrow().clone();
        self.aside("settings-read", Settings::load, move |app, disk| app.take_settings(disk, &was));
    }

    /// Settings as they are on the disk, unless something was changed here since the last save. `was`: what had been
    /// saved here when they were read.
    fn take_settings(&mut self, disk: Settings, was: &str) {
        self.see_not_saved();
        let saved = self.saved_body.borrow().clone();
        if self.settings.body() != saved {
            return;
        }
        // they may be from before what was saved meanwhile
        if saved != was {
            return self.read_settings();
        }
        let body = disk.body();
        if body != saved {
            self.adopt(disk, body);
        }
    }

    /// Goes on with these settings, and shows what's different.
    fn adopt(&mut self, disk: Settings, body: String) {
        let refilter = disk.show_hidden != self.settings.show_hidden || disk.hide_dotfiles != self.settings.hide_dotfiles || disk.folder_sizes != self.settings.folder_sizes || disk.git_hide_ignored != self.settings.git_hide_ignored;
        let title = disk.title_custom != self.settings.title_custom;
        self.settings = disk;
        *self.saved_body.borrow_mut() = body;
        if refilter {
            self.refilter_tabs();
        }
        self.apply_theme();
        if title {
            self.set_titlebar();
        }
    }

    /// Everything as after installing. What was set is kept in a file beside the settings, without which nothing is reset.
    fn factory_reset(&mut self) {
        if !self.settings.factory_reset {
            return;
        }
        let text = self.settings.text(&self.tab_list());
        let keep = move || {
            let file = config_dir().ok_or_else(|| tr("Not available").to_string())?.join(BEFORE_RESET);
            crate::util::write_safely(&file, &text).map_err(|e| e.to_string())
        };
        self.aside("factory-reset", keep, |app, kept| match kept {
            Ok(()) => {
                app.forget_places();
                // not saved yet, so all of it is
                app.adopt(Settings::load_from(None), String::new());
                app.set_titlebar();
                app.save_settings();
                log::info!("the settings were reset");
                app.toast(tr("Everything is as after installing"), false);
            }
            Err(e) => app.toast(trf!("Nothing was reset, as the settings couldn't be kept: {error}", error = e), true),
        });
    }

    /// What a tab lists depends on a setting that changed: rebuild every tab and rerun its search.
    fn refilter_tabs(&mut self) {
        for i in 0..self.tabs.len() {
            self.tabs[i].dirty = true;
            if self.tabs[i].searching() || !self.tabs[i].query.trim().is_empty() {
                let mut t = std::mem::replace(&mut self.tabs[i], Tab::new(0, Loc::ThisPc));
                self.query_changed(&mut t);
                self.tabs[i] = t;
            }
        }
    }

    fn screenshot(&mut self, ctx: &egui::Context) {
        /// Asks egui for a picture of the window, which arrives in `slot` a frame or two later.
        fn take_picture(ctx: &egui::Context, slot: &Arc<std::sync::Mutex<Option<Arc<egui::ColorImage>>>>) {
            let (slot, repaint) = (slot.clone(), ctx.clone());
            ctx.request_screenshot(move |image| {
                *slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(image);
                repaint.request_repaint();
            });
        }
        let Some(shot) = &mut self.shot else { return };
        shot.frames += 1;
        // off screen there's nothing to keep it to the screen's pace
        if std::env::var_os("DALERIS_TEST_BACKGROUND").is_some() {
            std::thread::sleep(Duration::from_millis(16));
        }
        let img = shot.taken.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
        if let (Some(img), Some(frame)) = (&img, shot.saving) {
            shot.saving = None;
            let stem = shot.path.with_extension("");
            let _ = save_png(Path::new(&format!("{}-{frame}.png", stem.display())), img);
            ctx.request_repaint();
            return;
        }
        if shot.saving.is_some() {
            ctx.request_repaint();
            return;
        }
        if let Some(pos) = shot.more.iter().position(|f| *f == shot.frames) {
            shot.more.remove(pos);
            shot.saving = Some(shot.frames);
            take_picture(ctx, &shot.taken);
            ctx.request_repaint();
            return;
        }
        if let Some(img) = img {
            if let Some(dir) = shot.path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = save_png(&shot.path, &img);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        let at = test_number("DALERIS_TEST_SHOT_FRAMES", 120);
        if shot.frames >= at && !shot.requested {
            shot.requested = true;
            take_picture(ctx, &shot.taken);
        }
        if shot.frames > at + 480 {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        ctx.request_repaint();
    }

    // ------------------------------------------------------------------ keyboard

    /// Files dragged past the edge of the window go on as Windows's own drag, which other apps understand: a browser's
    /// upload area, a mail, the desktop. Inside the window, Daleris's own drag shows where they can go.
    #[cfg(windows)]
    fn drag_out_of_window(&mut self, ctx: &egui::Context) {
        let Some(files) = egui::DragAndDrop::payload::<DragFiles>(ctx) else { return };
        // other apps can't read what's in an archive or on a server
        if files.0.first().is_some_and(|p| crate::archive::is_inside(p) || fsx::is_remote(p)) {
            return;
        }
        let (pos, down) = ctx.input(|i| (i.pointer.latest_pos(), i.pointer.primary_down()));
        // a window in front of Daleris takes the files too, as does the taskbar under a maximized one
        let inside = pos.is_some_and(|p| ctx.content_rect().shrink(2.0).contains(p)) && !shell::pointer_over_other_window(self.hwnd);
        if !down || inside {
            return;
        }
        egui::DragAndDrop::clear_payload(ctx);
        shell::drag_out(&files.0);
        self.drag_left_window = true;
        // what was moved elsewhere is gone from here
        for t in &mut self.tabs {
            t.dirty = true;
        }
        ctx.request_repaint();
    }

    fn keyboard(&mut self, ctx: &egui::Context, t: &mut Tab) {
        if self.record_keys(ctx) {
            return;
        }
        if self.popup.is_some() || self.op_dialog_open() || self.activity_keys(ctx) {
            return; // the open menu owns Enter / Escape
        }
        // Escape while dragging files puts them down where they were
        if egui::DragAndDrop::has_payload_of_type::<DragFiles>(ctx) && ctx.input(|i| i.key_pressed(Key::Escape)) {
            egui::DragAndDrop::clear_payload(ctx);
            return;
        }
        // while the shelf has the keys, the list doesn't get them
        let on_shelf = self.shelf.keys;
        // the file dialog has its own order for Tab, and the filter lists to choose from with these keys
        if self.row_count(t) > 0 && !t.loc.is_page() && !on_shelf && !t.filter_open && self.picker.is_none() {
            list_takes_keys(ctx);
        }
        // Esc has taken the keyboard from the field by now, and is meant for it alone
        let typing = ctx.egui_wants_keyboard_input() || self.editing_address.is_some() || self.naming.is_some() || self.own_icons.picking(ctx);
        if on_shelf && !typing {
            self.shelf_keys(ctx, t);
        }
        let typing = typing || on_shelf;
        let (mods, events, focused) = ctx.input(|i| (i.modifiers, i.events.clone(), i.focused));
        let n = self.row_count(t);
        let mut moved: Option<usize> = None;

        // Ctrl+V with only files on the clipboard never reaches egui as an event
        #[cfg(windows)]
        if shell::take_paste() && focused {
            let keys = shortcuts::Combo::pasted();
            if let Some(s) = self.keys.find((keys, None)) {
                self.run_shortcut(s, keys, t, typing);
            }
        }
        #[cfg(not(windows))]
        let _ = focused;
        // a mouse's back and forward buttons, or a keyboard's keys for them, sent as such by mouse software
        #[cfg(windows)]
        match shell::take_app_command() {
            Some(shell::AppNav::Back) => self.acts.push(Act::Back),
            Some(shell::AppNav::Forward) => self.acts.push(Act::Forward),
            None => {}
        }

        for ev in &events {
            if self.quick_look_takes(ev, typing) || (!typing && t.loc == Loc::Duplicates && self.duplicates_key(ev)) {
                continue;
            }
            // Linux/macOS: Ctrl/Cmd+V arrives as a paste event; it may carry paths copied in another file manager
            #[cfg(not(windows))]
            if let (egui::Event::Paste(text), false) = (ev, typing) {
                shell::clipboard_offer_text(text);
                if std::mem::take(&mut self.paste_asked) || self.keys.find((shortcuts::Combo::pasted(), None)).is_some_and(|s| s.id == "paste") {
                    self.acts.push(Act::Paste);
                    continue;
                }
            }
            if let Some(keys) = shortcuts::Combo::pressed(ev) {
                if let Some(s) = self.keys.find(keys) {
                    self.run_shortcut(s, keys.0, t, typing);
                    continue;
                }
            }
            match ev {
                // the side buttons of a mouse, on letting go as in Explorer
                egui::Event::PointerButton { button: egui::PointerButton::Extra1, pressed: false, .. } => self.acts.push(Act::Back),
                egui::Event::PointerButton { button: egui::PointerButton::Extra2, pressed: false, .. } => self.acts.push(Act::Forward),
                egui::Event::Key { key: Key::BrowserBack, pressed: true, .. } => self.acts.push(Act::Back),
                egui::Event::Key { key: Key::BrowserForward, pressed: true, .. } => self.acts.push(Act::Forward),
                egui::Event::Text(s) if !typing && !mods.command && n > 0 && !t.searching() => {
                    // type-ahead: jump to the next name starting with what was typed
                    // (an Esc earlier in this frame can have ended a search with more rows than the folder)
                    let n = n.min(t.view.len());
                    let (buf, at) = &mut t.typeahead;
                    if at.elapsed() > Duration::from_millis(900) {
                        buf.clear();
                    }
                    // no name starts with one: by itself it's the key for the preview
                    if buf.is_empty() && s == " " {
                        continue;
                    }
                    buf.push_str(&s.to_lowercase());
                    *at = Instant::now();
                    let prefix = buf.clone();
                    let start = t.cursor.map(|c| if prefix.chars().count() == 1 { c + 1 } else { c }).unwrap_or(0);
                    let hit = (0..n).map(|k| (start + k) % n).find(|&i| t.entries[t.view[i] as usize].lower.starts_with(&prefix));
                    if let Some(i) = hit {
                        moved = Some(i);
                    }
                }
                egui::Event::Key { key: k, pressed: true, modifiers: m, .. } if !typing => {
                    let cur = t.cursor;
                    let icons = self.settings.view == View::Icons;
                    let by_lines = |lines: isize| Some(cur.map_or(0, |c| lines_away(c, lines, n, t.cols)));
                    match k {
                        Key::ArrowDown if n > 0 => moved = by_lines(1),
                        Key::ArrowUp if n > 0 && !m.alt => moved = by_lines(-1),
                        Key::ArrowRight if n > 0 && icons && !m.alt => moved = Some(cur.map(|c| (c + 1).min(n - 1)).unwrap_or(0)),
                        Key::ArrowLeft if n > 0 && icons && !m.alt => moved = Some(cur.map(|c| c.saturating_sub(1)).unwrap_or(0)),
                        Key::PageDown if n > 0 => moved = by_lines(t.lines as isize),
                        Key::PageUp if n > 0 => moved = by_lines(-(t.lines as isize)),
                        Key::Home if n > 0 => moved = Some(0),
                        Key::End if n > 0 => moved = Some(n - 1),
                        Key::Escape if self.quick_look.is_some() => self.quick_look = None,
                        Key::Escape => {
                            if t.searching() || !t.query.is_empty() {
                                t.query.clear();
                                t.search = None;
                                t.dirty = true;
                            } else {
                                t.sel.clear();
                                self.update_sel_info(t);
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        if let Some(i) = moved {
            if let Some(r) = self.rows(t, i..i + 1).first() {
                if mods.shift {
                    let a = t.anchor.unwrap_or(i);
                    let (lo, hi) = (a.min(i), a.max(i));
                    t.sel = self.rows(t, lo..hi + 1).into_iter().map(|r| r.key).collect();
                } else {
                    t.sel.clear();
                    t.sel.insert(r.key.clone());
                    t.anchor = Some(i);
                }
                t.cursor = Some(i);
                t.scroll_to = Some(i);
                self.update_sel_info(t);
            }
        }
    }

    fn dropped_files(&mut self, ctx: &egui::Context, t: &Tab) {
        #[cfg(windows)]
        shell::set_drop_folder(t.dir().filter(|_| !t.searching()));
        #[cfg(windows)]
        shell::want_links(t.loc == Loc::Downloads);
        let files: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if !files.is_empty() && ctx.input(|i| i.pointer.interact_pos()).is_some_and(|p| self.shelf.is_at(p)) {
            self.acts.push(Act::Shelf(shelf::Do::Put(files)));
        } else if !files.is_empty() && t.dir().is_some() {
            self.acts.push(Act::Import(files));
        }
    }

    fn start_address_edit(&mut self, t: &Tab) {
        self.editing_address = Some(match &t.loc {
            Loc::Dir(p) if fsx::is_shell(p) => crate::shellpath::address_text(p, tr("This PC"), &crate::shellpath::title(&crate::shellpath::root_of(p).unwrap_or_default(), tr("Portable device"))),
            Loc::Dir(p) if fsx::is_remote(p) => crate::remote::shown(p),
            Loc::Dir(p) => p.to_string_lossy().to_string(),
            _ => String::new(),
        });
        self.focus_address = true;
        self.begin_address();
    }
}

/// Is this the window kept ready for Win + E, still out of sight? It writes nothing and looks for no updates until shown.
fn waits_for_win_e() -> bool {
    #[cfg(windows)]
    return crate::ready::claimed() || READY_WAITING.load(Ordering::Relaxed);
    #[cfg(not(windows))]
    false
}

/// The ready window has taken its pipe out of `claimed` and not been shown yet.
#[cfg(windows)]
static READY_WAITING: AtomicBool = AtomicBool::new(false);

impl App {
    /// The drive or mount a path lives on (the deepest mount point that contains it).
    fn drive_for(&self, p: &Path) -> Option<&Drive> {
        self.drives.iter().filter(|d| fsx::is_under(p, &d.root)).max_by_key(|d| d.root.as_os_str().len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tab that shows items of these names, in this order.
    fn tab_of<S: AsRef<std::ffi::OsStr>>(names: &[S]) -> Tab {
        let mut t = Tab::new(1, Loc::Dir(PathBuf::from("/x")));
        show(&mut t, names);
        t
    }

    fn show<S: AsRef<std::ffi::OsStr>>(t: &mut Tab, names: &[S]) {
        let entry = |n: &S| {
            let (os, name) = (n.as_ref(), Arc::from(n.as_ref().to_string_lossy()));
            Entry { lower: fsx::lower_of(&name), name, is_dir: false, size: 1, mtime: 0, ctime: 0, atime: 0, attrs: 0, raw: os.to_str().is_none().then(|| os.into()) }
        };
        t.entries = names.iter().map(entry).collect();
        t.view = (0..names.len() as u32).collect();
    }

    #[cfg(unix)]
    #[test]
    fn items_whose_names_look_the_same_are_selected_one_by_one() {
        use std::os::unix::ffi::OsStrExt;
        let names = [&b"K\xe4se.txt"[..], b"K\xf6se.txt", b"K%E4se.txt"].map(std::ffi::OsStr::from_bytes);
        let mut t = tab_of(&names);
        assert_eq!(t.entries[0].name, t.entries[1].name, "they do look the same");
        for (i, name) in names.iter().enumerate() {
            t.sel = HashSet::from([t.entries[i].key().into_owned()]);
            assert_eq!(t.selected().map(|e| e.os_name()).collect::<Vec<_>>(), [*name]);
            let path = Path::new("/x").join(name);
            assert_eq!(path_of_key(&key_of(path.as_os_str())), path, "as in what a search found");
        }
        t.renamed(&[(PathBuf::from("/x").join(names[1]), "/x/b.txt".into())]);
        assert_eq!((t.entries[0].os_name(), &*t.entries[1].name), (names[0], "b.txt"));
    }

    #[test]
    fn a_folder_that_changes_all_the_time_is_read_all_the_same() {
        let mut t = tab_of(&["a"]);
        let ms = Duration::from_millis;
        let start = t.load_start + Duration::from_secs(60);
        t.load_time = Some(ms(1));
        t.changed(start);
        t.changed(start + ms(100));
        assert_eq!(t.refresh_at, Some(start + ms(120)), "what changes later doesn't put it off");
        // right after it was read, one that takes long gets a rest
        (t.refresh_at, t.load_start, t.load_time) = (None, start, Some(ms(500)));
        t.changed(start + ms(510));
        assert_eq!(t.refresh_at, Some(start + ms(3000)));
        // and nothing says so each time
        (t.loading, t.refreshing, t.load_start) = (true, true, Instant::now());
        assert!(!t.waits());
        t.refreshing = false;
        assert!(t.waits(), "but the first time it does");
    }

    #[test]
    fn the_cursor_stays_on_its_item_when_others_come_and_go() {
        let mut t = tab_of(&["m1", "m2", "m3"]);
        (t.cursor, t.anchor) = (Some(1), Some(2));
        let on = t.on();
        show(&mut t, &["a1", "a2", "m1", "m2", "m3"]);
        t.stay_on(on);
        assert_eq!((t.cursor, t.anchor), (Some(3), Some(4)));
        let on = t.on();
        show(&mut t, &["a1", "m2"]);
        t.stay_on(on);
        assert_eq!((t.cursor, t.anchor), (Some(1), Some(1)), "at the end where its item has gone");
    }

    #[test]
    fn up_and_down_go_a_line_among_large_icons() {
        // 0 1 2 3 / 4 5 6 7 / 8 9
        let go = |c, lines| lines_away(c, lines, 10, 4);
        assert_eq!((go(1, 1), go(5, 1), go(5, -1)), (5, 9, 1));
        assert_eq!((go(6, 1), go(8, 1), go(2, -1)), (9, 8, 2), "to the last item, and no further than the lines go");
        assert_eq!((go(1, 5), go(9, -5)), (9, 1));
        let list = |c, lines| lines_away(c, lines, 10, 1);
        assert_eq!((list(0, 1), list(9, 1), list(0, -1), list(3, 18), list(3, -18)), (1, 9, 0, 9, 0));
    }

    #[test]
    fn previews_are_kept_by_what_they_take_up() {
        assert_eq!(too_many_thumbs(&[1000; 800], 0), 0);
        assert_eq!(too_many_thumbs(&[1000; 803], 0), 3);
        assert_eq!(too_many_thumbs(&[1 << 20; 200], 40), 50);
        assert_eq!(too_many_thumbs(&[1 << 20; 200], 180), 20, "what's on the screen stays");
    }

    #[test]
    fn only_the_commonest_types_are_measured() {
        let endings: Vec<String> = (0..5000).map(|i| i.to_string()).collect();
        let mut counts: HashMap<(&str, bool), usize> = endings.iter().map(|e| ((e.as_str(), false), 1)).collect();
        counts.insert(("txt", false), 9);
        let got = commonest(counts);
        assert_eq!((got.len(), &got[0]), (200, &("txt".to_string(), false, 9)));
    }

    #[test]
    fn only_a_picture_reaching_its_corners_gets_an_edge() {
        let mut px = vec![255u8; 3 * 2 * 4];
        assert!(fills_its_corners(3, 2, &px));
        px[(3 + 2) * 4 + 3] = 0; // the last corner is see-through, as an icon's is
        assert!(!fills_its_corners(3, 2, &px));
        assert!(!fills_its_corners(0, 0, &[]) && !fills_its_corners(3, 3, &px));
    }

    #[cfg(not(windows))]
    #[test]
    fn a_drop_on_another_drive_copies() {
        let d = std::env::temp_dir().join(format!("daleris-drop-{}", std::process::id()));
        std::fs::create_dir_all(d.join("to")).unwrap();
        std::fs::write(d.join("a.txt"), "a").unwrap();
        let plan = |dest: &Path| drop_plan(&[d.join("a.txt")], dest, DropMode::Auto).map(|(op, _)| op);
        assert!(matches!(plan(&d.join("to")), Ok(Op::Move)), "a move on the same drive");
        // /proc is a drive of its own wherever this runs
        assert!(matches!(plan(Path::new("/proc")), Ok(Op::Copy)));
        assert!(matches!(plan(&d.join("missing")), Ok(Op::Copy)), "a folder that can't be looked at counts as another drive");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(windows)]
    #[test]
    fn a_drive_letter_is_one_drive_whatever_its_case() {
        let plan = drop_plan(&[PathBuf::from(r"c:\Work\a.txt")], Path::new(r"C:\Other"), DropMode::Auto);
        assert!(matches!(plan, Ok((Op::Move, _))), "a move on the same drive");
        let plan = drop_plan(&[PathBuf::from(r"\\SERVER\share\a.txt")], Path::new(r"\\server\share\b"), DropMode::Auto);
        assert!(matches!(plan, Ok((Op::Move, _))));
        assert!(matches!(drop_plan(&[PathBuf::from(r"C:\a.txt")], Path::new(r"D:\"), DropMode::Auto), Ok((Op::Copy, _))));
    }

    /// Frames of a window, each with a key pressed in it.
    fn keys(ctx: &egui::Context, keys: &[Key], mut add: impl FnMut(&mut Ui)) {
        for key in keys {
            let event = egui::Event::Key { key: *key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
            ctx.run_ui(egui::RawInput { events: vec![event], ..Default::default() }, &mut add).textures_delta.clear();
        }
    }

    #[test]
    fn enter_on_cancel_only_cancels() {
        for (tabs, go, cancel) in [(0, true, false), (1, true, false), (2, false, true)] {
            let (ctx, mut said) = (egui::Context::default(), (false, false));
            keys(&ctx, &[&[Key::Tab, Key::Tab][..tabs], &[Key::Enter]].concat(), |ui| {
                said.0 |= ui.add(primary_button("Delete", true)).clicked() || ops::enter_says_yes(ui);
                said.1 |= ui.add(secondary_button("Cancel")).clicked();
            });
            assert_eq!(said, (go, cancel), "after {tabs} times Tab");
        }
        // in a field it's a yes, whether that keeps the keyboard or gives it up
        for lines in [false, true] {
            let (ctx, mut text, mut yes) = (egui::Context::default(), String::new(), false);
            keys(&ctx, &[Key::Tab, Key::Enter], |ui| {
                ui.add(if lines { egui::TextEdit::multiline(&mut text) } else { egui::TextEdit::singleline(&mut text) });
                yes |= ops::enter_says_yes(ui);
            });
            assert!(yes, "{lines}");
        }
    }

    #[test]
    fn the_list_gets_its_keys_back_from_a_button_but_not_from_a_field() {
        let after = |key: Key, field: bool| {
            let (ctx, mut text) = (egui::Context::default(), String::new());
            keys(&ctx, &[Key::Tab, key], |ui| {
                list_takes_keys(ui.ctx());
                _ = if field { ui.text_edit_singleline(&mut text) } else { ui.button("Sort") };
            });
            ctx.memory(|m| m.focused().is_some())
        };
        assert!(!after(Key::ArrowDown, false) && !after(Key::Home, false));
        assert!(after(Key::ArrowRight, false) && after(Key::Enter, false), "these are the button's");
        assert!(after(Key::ArrowDown, true) && after(Key::End, true));
    }

    #[test]
    fn arrows_change_a_dropdown_and_stay_on_it() {
        let (ctx, mut at) = (egui::Context::default(), 1);
        let items = ["a", "b", "c", "d"].map(|l| (l.to_string(), true));
        keys(&ctx, &[Key::Tab, Key::F1, Key::ArrowDown, Key::ArrowDown], |ui| {
            if let Some(i) = field_dropdown(ui, "x", 100.0, &items[at].0, &items, Some(at), true).1 {
                at = i;
            }
            _ = ui.button("the next setting");
        });
        assert_eq!(at, 3);
    }

    #[test]
    fn a_row_of_buttons_wraps_and_a_long_rule_keeps_to_it() {
        let (mut buttons, mut chips) = (Vec::new(), Vec::new());
        let ctx = egui::Context::default();
        let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(428.0, 600.0));
        ctx.run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| {
            ui.horizontal_wrapped(|ui| buttons = ["Sostituisci", "Solo se più recente", "Mantieni entrambi", "Ignora", "Interrompi"].map(|l| settings_page::button(ui, None, l, true).rect).to_vec());
            ui.horizontal_wrapped(|ui| chips = ["node_modules", &"/a/long/folder".repeat(20), "/x"].map(|l| settings_page::rule_chip(ui, l, false, None).response.rect).to_vec());
        }).textures_delta.clear();
        assert!(buttons.iter().chain(&chips).all(|r| r.right() <= 428.0), "{buttons:?} {chips:?}");
        assert!(buttons[4].top() > buttons[0].bottom());
        assert!(chips[1].top() > chips[0].top() && chips.iter().all(|r| r.height() == chips[0].height()), "{chips:?}");
    }

    #[test]
    fn a_previews_key_says_which_file_it_is_for() {
        assert_eq!(name_in_key("t:256:false:c:\\users\\nora\\pictures\\hot air balloon.jpg:133"), "hot air balloon.jpg");
        assert_eq!(name_in_key("t:256:true:/home/nora/a:b.jpg:0"), "a:b.jpg");
    }

    #[test]
    fn a_failed_windows_icon_is_asked_for_again_for_minutes() {
        let waits: Vec<f64> = (1..ICON_TRIES).map(icon_retry_after).collect();
        assert_eq!(&waits[..5], &[2.0, 4.0, 8.0, 16.0, 30.0]);
        assert!(waits.iter().all(|&w| w <= 30.0));
        let total: f64 = waits.iter().sum();
        assert!((180.0..=300.0).contains(&total), "{total}");
    }

    #[test]
    fn the_logo_and_name_stand_in_for_the_settings_button_only_while_shown() {
        let mut s = Settings::defaults();
        assert!(s.shows_gear() && !s.brand_opens_settings(), "a settings button of its own by default");
        assert!(s.set_value("title_brand_settings", "1"));
        assert!(s.brand_opens_settings() && !s.shows_gear());
        s.title_logo = false;
        assert!(!s.brand_opens_settings() && s.shows_gear(), "with nothing to click, the button comes back");
        s.title_name = true;
        assert!(s.brand_opens_settings());
        s.title_custom = false;
        s.title_gear = false;
        assert!(!s.brand_opens_settings() && s.shows_gear(), "the standard title bar has no logo, so the button can't go");
    }

    #[test]
    fn the_bar_takes_dividers_and_commands_of_ones_own() {
        let mut s = Settings::load_from(Some("version=3\nrleft=new|sep7|cut|sepx|bar:gone\ncmd=ribbon\tOpen | here\tcode {dir}\ncmd=all\tEdit\tcode {path}\n".into()));
        let key = s.custom[0].key();
        assert_eq!(key, "bar:open   here");
        assert_eq!(s.ribbon_left[..3], ["new", "sep7", "cut"]);
        assert!(s.ribbon_left.ends_with(&[key.clone(), "git".into()]), "a new one is at the end, before what comes and goes");
        assert!(!s.ribbon_left.iter().any(|id| id == "sepx" || id == "bar:gone" || id.starts_with("custom:")));
        s.ribbon_left.retain(|id| *id != key);
        s.ribbon_left.insert(0, key.clone());
        s.ribbon_hidden.insert(key.clone());
        let again = Settings::load_from(Some(format!("version=3\n{}", s.body())));
        assert!(again.ribbon_left[0] == key && again.ribbon_hidden.contains(&key), "it stays where it was put");
        s.custom.remove(0);
        s.fix_ribbon();
        assert!(!s.ribbon_left.contains(&key) && !s.ribbon_hidden.contains(&key));
    }

    #[test]
    fn the_preview_pane_stays_as_wide_as_it_was_made() {
        let load = |line: &str| Settings::load_from(Some(format!("version=3\n{line}\n")));
        assert!(Settings::defaults().preview_w.is_none() && !Settings::defaults().body().contains("preview_w"));
        assert_eq!(Settings::load_from(Some(load("preview_w=512").text(&[]))).preview_w, Some(512.0));
        assert_eq!([load("preview_w=5").preview_w, load("preview_w=NaN").preview_w, load("preview_w=wide").preview_w], [Some(PREVIEW_LEAST), None, None]);
    }

    #[test]
    fn the_branch_is_on_the_bar_unless_it_was_off() {
        let shown = |s: &Settings| s.ribbon_shown(&s.ribbon_left).last().is_some_and(|id| id == "git");
        let was = |on: u8| Settings::load_from(Some(format!("version=3\ngit_branch={on}\nrleft=new|cut|sort|filter|view\nrhide=cut\n")));
        assert!(shown(&was(1)) && !shown(&was(0)));
        let mut s = was(0);
        assert!(s.ribbon_hidden.contains("cut") && s.git_branch);
        s.ribbon_hidden.remove("git");
        assert!(shown(&Settings::load_from(Some(s.text(&[])))), "put back there, it stays");
    }

    #[test]
    fn some_buttons_are_on_the_bar_once_theyre_put_there() {
        for extra in RIBBON_EXTRA {
            let shown = |s: &Settings| s.ribbon_shown(&s.ribbon_right).iter().any(|id| id == extra);
            let mut s = Settings::defaults();
            // as an older Daleris left it
            assert!(s.set_value("rright", "terminal|shelf") && s.set_value("rhide", "terminal"));
            s.fix_ribbon();
            assert!(!shown(&s) && s.ribbon_hidden.contains(extra) && s.ribbon_hidden.contains("terminal"));
            s.ribbon_hidden.remove(extra);
            s.fix_ribbon();
            assert!(shown(&s), "and it stays there");
        }
    }

    #[test]
    fn the_preview_button_is_at_the_edge_unless_it_was_moved() {
        let load = |version: u32, right: &str| Settings::load_from(Some(format!("version={version}\nrright={right}\n"))).ribbon_right.join("|");
        let now = "more|terminal|hidden|panes|shelf|duplicates|clone|downloads|preview";
        assert_eq!(load(1, "more|terminal|hidden|panes|preview"), now);
        assert_eq!(load(1, "more|terminal|hidden|panes|preview|downloads"), now, "the downloads are in the title bar now");
        assert_eq!(load(1, "more|terminal|hidden|panes|preview|shelf|downloads|duplicates|clone"), now);
        assert_eq!(load(1, "preview|terminal|more|hidden|panes|shelf|downloads|duplicates|clone"), "preview|terminal|more|hidden|panes|shelf|duplicates|clone|downloads", "somebody's own order");
        let own = "more|terminal|hidden|panes|preview|shelf|downloads|duplicates|clone";
        assert_eq!(load(3, own), own, "moved there since");
    }

    #[test]
    fn factory_settings_are_those_of_a_first_run() {
        let mine = Settings::load_from(Some("version=3\ntheme=1\ncmd=all\tSay\techo\nserver=sftp://me@nas/data\nmgroup=group:1\tapp:zip\tRotate\nfactory_reset=0\n".into()));
        assert!(!mine.factory_reset && !mine.custom.is_empty() && mine.body().contains("factory_reset=0"));
        let fresh = Settings::load_from(None);
        assert!(fresh.factory_reset && fresh.custom.is_empty() && fresh.servers.is_empty() && fresh.menu_groups.is_none());
        assert_eq!(fresh.body(), Settings::load_from(Some(fresh.text(&[]))).body(), "and they stay so");
    }

    #[test]
    fn without_tabs_no_folder_is_sent_to_a_running_window() {
        let shared = |s: &Settings| s.explorer_switches().iter().any(|(f, on)| *f == crate::integration::Feature::SingleWindow && *on);
        let mut s = Settings::defaults();
        assert!(!s.no_tabs, "tabs unless set otherwise");
        assert!(s.set_value("exp_single", "1") && shared(&s));
        assert!(s.set_value("no_tabs", "1") && !shared(&s));
        assert!(s.body().contains("no_tabs=1") && s.body().contains("exp_single=1"), "that switch keeps its own setting");
    }

    #[test]
    fn new_tabs_open_this_pc_unless_set_otherwise() {
        let mut s = Settings::defaults();
        assert_eq!(s.new_tab, "thispc");
        assert!(!s.body().contains("new_tab="), "the default isn't written");
        for v in ["same", "home", r"D:\Projects"] {
            assert!(s.set_value("new_tab", v));
            assert_eq!(s.new_tab, v);
            assert!(s.body().contains(&format!("new_tab={v}\n")));
        }
        s.set_value("new_tab", " ");
        assert_eq!(s.new_tab, "thispc", "an empty value is the default");
    }

    #[test]
    fn a_new_settings_file_follows_windows_theme() {
        assert_eq!(Settings::defaults().theme, 0);
        let mut s = Settings::defaults();
        s.set_value("theme", "x");
        assert_eq!(s.theme, 0);
    }

    /// Changing any one setting leaves every other as it was, whatever they're at: nothing in the settings file stands
    /// for something else in it.
    #[test]
    fn no_setting_changes_another() {
        let others = |s: &Settings, key: &str| s.value_lines().into_iter().filter(|(k, _)| *k != key).collect::<Vec<_>>();
        let values = [("look", vec!["explorer", "daleris"]), ("animations", vec!["system", "on", "off"]), ("background", vec!["solid", "mica", "clear"]), ("theme", vec!["0", "1", "2"]), ("accent2", vec!["0", "3", "7"]), ("window_clear", vec!["0", "50", "100"])];
        for which in EVERY_PRESET {
            let mut s = Settings::defaults();
            s.preset(which);
            for (key, was) in s.value_lines() {
                let all = values.iter().find(|(k, _)| *k == key).map_or(vec!["0", "1"], |(_, v)| v.clone());
                for v in all {
                    let before = others(&s, key);
                    assert!(s.set_value(key, v), "{key}");
                    assert_eq!(others(&s, key), before, "{key}={v} changed something else");
                }
                s.set_value(key, &was);
            }
        }
    }

    #[test]
    fn theme_accent_and_look_all_count_together() {
        for (explorer, (theme, accent)) in [true, false].into_iter().flat_map(|e| [(1, 0), (2, 0), (1, 4), (2, 4)].map(|t| (e, t))) {
            let s = Settings { explorer, theme, accent, background: "solid".into(), ..Settings::defaults() };
            let p = s.palette();
            assert_eq!((p.explorer, p.dark, p.accent), (explorer, theme == 1, if theme == 1 { ACCENTS[accent].1 } else { ACCENTS[accent].2 }));
            assert_eq!(p.side == p.bg, explorer, "Explorer's sidebar is the colour of its list");
        }
    }

    #[test]
    fn the_background_is_one_choice() {
        let with = |b: &str| Settings { background: b.into(), window_clear: 40, ..Settings::defaults() };
        assert_eq!(["solid", "mica", "clear"].map(|b| (with(b).wants_mica(), with(b).clear())), [(false, 0), (cfg!(windows), 0), (false, 40)]);
    }

    const EVERY_PRESET: [Preset; 4] = [Preset::Explorer, Preset::Enhanced, Preset::Mica, Preset::Daleris];

    #[test]
    fn the_presets_set_what_they_say_and_leave_what_is_managed() {
        let value = |s: &Settings, k: &str| s.value_lines().into_iter().find(|(n, _)| *n == k).unwrap_or_else(|| panic!("{k} is no setting")).1;
        let same = |k: &str, a: &str, b: &str| if k == "rhide" { a.split('|').collect::<HashSet<_>>() == b.split('|').collect() } else { a == b };
        policy::HERE.set(Some(Default::default()));
        // whichever was pressed before, each gives the same, and only what it says
        for first in EVERY_PRESET {
            for which in EVERY_PRESET {
                let mut s = Settings { theme: 2, regex_search: true, ..Settings::defaults() };
                s.ribbon_hidden.insert("bar:mine".into());
                s.preset(first);
                let before = s.value_lines();
                s.preset(which);
                assert!(s.ribbon_hidden.remove("bar:mine") && s.regex_search);
                for (k, was) in before {
                    let set = PRESETS.iter().find(|p| p.0 == k).map(|p| p.1[which as usize]).filter(|v| *v != KEEP);
                    match set {
                        Some("system") if k == "iconpack" => assert_eq!(value(&s, k), if prefers_bundled_icons() { "flat" } else { "system" }),
                        Some(v) => assert!(same(k, &value(&s, k), v), "{which:?} after {first:?}: {k}"),
                        None => assert_eq!(value(&s, k), was, "{which:?} changed {k}"),
                    }
                }
            }
        }
        let mut s = Settings::defaults();
        s.preset(Preset::Enhanced);
        assert!(s.explorer && s.activity && s.transfer_window == "none", "the activity center alone");
        policy::HERE.set(Some(Arc::new(policy::Policy { fixed: vec![("look", "explorer".into()), ("density", "0".into())], ..Default::default() })));
        s.preset(Preset::Daleris);
        assert!(s.explorer && s.density == 0 && s.background == "solid", "what's managed stays, the rest is set");
        policy::HERE.set(None);
    }

    #[test]
    fn a_file_from_before_the_look_was_one_setting_looks_the_same() {
        let lines = |text: &str, windows: bool| Settings::one_look(text, 3, windows).lines().map(String::from).collect::<Vec<_>>();
        assert_eq!(lines("version=3\n", true), ["version=3"], "who changed nothing keeps the defaults");
        assert_eq!(lines("version=3\ntheme=1\n", false), ["version=3", "theme=1"]);
        assert_eq!(lines("theme=2\naccent2=3\ndensity=1\n", true), ["density=1"], "Explorer's colours followed Windows, whatever these said");
        assert_eq!(lines("theme=1\nexplorer_colours=0\n", true), ["theme=1", "look=explorer"], "a theme of one's own, in Explorer's shapes");
        assert_eq!(lines("explorer_colours=0\nexplorer_lines=0\nexplorer_mica=0\ntheme=1\n", true), ["theme=1", "look=daleris", "background=solid"]);
        assert_eq!(lines("window_clear=60\n", true), ["window_clear=60", "background=clear"], "see-through went before Mica");
        assert_eq!(lines("window_clear=0\n", true), ["background=mica"]);
        assert_eq!(lines("explorer_colours=1\nexplorer_mica=1\ntheme=2\n", false), ["theme=2", "look=explorer", "background=solid"], "there was never Mica elsewhere");
        // a choice under a policy is still there when that's gone
        policy::HERE.set(Some(Arc::new(policy::Policy { fixed: vec![("look", "explorer".into())], ..Default::default() })));
        let managed = Settings::load_from(Some("version=3\nexplorer_colours=0\nexplorer_lines=0\n".into()));
        assert!(managed.explorer && managed.body().contains("look=daleris\n"));
        policy::HERE.set(None);
    }

    #[test]
    fn values_that_mean_nothing_are_the_default() {
        let mut s = Settings::defaults();
        for (k, v) in [("theme", "9"), ("accent2", "99"), ("look", "win11"), ("background", "glass")] {
            s.set_value(k, v);
        }
        assert_eq!((s.theme, s.accent, s.explorer, s.background.as_str()), (0, ACCENTS.len(), cfg!(windows), "solid"));
    }

    /// Anything new in the settings file has to be something administrators can set too.
    #[test]
    fn folder_sorts_survive_the_settings_file() {
        let mut s = Settings::defaults();
        let spec = SortSpec { key: SortKey::Created, asc: false, dirs_first: false };
        s.folder_sorts.insert("c:\\some folder".to_string(), spec);
        let body = s.body();
        let line = body.lines().find(|l| l.starts_with("fsort=")).expect("written");
        let (folder, written) = line["fsort=".len()..].split_once(char::from(9)).expect("two parts");
        assert_eq!(folder, "c:\\some folder");
        assert_eq!(SortSpec::decode(written), Some(spec));
        s.folder_sorts.insert("/srv/a\tb".into(), spec);
        s.folder_firsts = [("/srv/a\tb".to_string(), false), ("/srv/c".to_string(), true)].into();
        let again = Settings::load_from(Some(s.body()));
        assert!(again.folder_sorts == s.folder_sorts, "also with a tab in its name");
        assert_eq!(again.folder_firsts, s.folder_firsts, "folders first is a choice of its own");
    }

    /// On Linux and macOS a name can hold a line break, and what comes after it must not become a setting.
    #[test]
    fn a_name_never_writes_a_line_into_the_settings_file() {
        let evil = "/srv/a\ncmd=all\tOpen\tsh evil.sh\r\nauto_update=0\ngittrust=/srv/b\tx\n";
        let mut s = Settings::load_from(Some("version=3\n".into()));
        s.auto_update = true;
        s.section_mut("quick").unwrap().pins.push(evil.into());
        s.section_mut("quick").unwrap().title = evil.replace('\t', " ");
        s.folder_sorts.insert(evil.into(), SortSpec::downloads());
        s.folder_firsts.insert(evil.into(), true);
        s.side_hidden.insert(format!("quick|{evil}"));
        s.side_order.insert("quick".into(), vec![evil.into()]);
        s.new_tab = evil.trim().into();
        let again = Settings::load_from(Some(s.text(&[evil.into(), "/srv/ü %41".into()])));
        assert!(again.custom.is_empty() && again.auto_update && again.git_trusted.is_empty());
        assert_eq!(again.tabs, [PathBuf::from(evil), PathBuf::from("/srv/ü %41")], "and it isn't forgotten");
        assert_eq!(again.body(), s.body());
        assert!(s.text(&["/srv/ü %41".into()]).ends_with("\ntab=/srv/ü %41\n"), "other names stay readable");
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn pins_and_tabs_can_have_names_that_are_not_unicode() {
        use std::os::unix::ffi::OsStrExt;
        let odd = PathBuf::from(std::ffi::OsStr::from_bytes(b"/srv/M\xfcller"));
        let mut s = Settings::defaults();
        s.section_mut("quick").unwrap().pins.push(odd.clone());
        let mut again = Settings::load_from(Some(s.text(std::slice::from_ref(&odd))));
        assert_eq!(again.tabs, [odd.clone()]);
        assert_eq!(again.section_mut("quick").unwrap().pins, [odd]);
    }

    #[test]
    fn saving_the_tabs_leaves_the_rest_of_the_file_alone() {
        let there = "version=3\nopen_archives=0\ntab=/srv/old\nfrom_a_newer_one=1\ntab%=/srv/a%0Ab\n";
        assert_eq!(with_tabs(there, &tab_lines(&["/srv/new".into()])), "version=3\nopen_archives=0\nfrom_a_newer_one=1\ntab=/srv/new\n");
    }

    #[test]
    fn a_policy_that_comes_and_goes_leaves_the_persons_own_settings() {
        let under = |s: &Settings, fixed: Vec<(&'static str, String)>| s.under_next(|| policy::HERE.set(Some(Arc::new(policy::Policy { fixed, ..Default::default() }))));
        let lines = |s: &Settings| { let b = s.body(); let mut l: Vec<String> = b.lines().map(String::from).collect(); l.sort(); l };
        let pins = |s: &Settings| s.sections.iter().flat_map(|s| s.pins.clone()).collect::<Vec<_>>();
        policy::HERE.set(Some(Default::default()));
        let mine = Settings::load_from(Some("version=4\ntheme=2\nsection=network\t1\t0\tNetwork\nsection=quick\t1\t0\tQuick access\nspin=quick\t/srv/mine\n".into()));
        let own = lines(&mine);
        let managed = under(&mine, vec![("theme", "1".into()), (policy::SIDEBAR_PINS, "/srv/theirs".into()), (policy::SIDEBAR_ORDER, "quick|network".into())]);
        assert!(managed.theme == 1 && pins(&managed) == [PathBuf::from("/srv/theirs")], "the policy counts");
        assert_eq!(lines(&managed), own, "and the file still has the person's");
        let after = under(&managed, vec![]);
        assert!(after.theme == 2 && pins(&after) == [PathBuf::from("/srv/mine")]);
        assert_eq!(after.body(), mine.body());
        policy::HERE.set(None);
    }

    #[test]
    fn the_new_defaults_are_what_was_asked_for() {
        let s = Settings::defaults();
        assert!(s.hide_dotfiles, "dotfiles and dotfolders are hidden unless someone shows them");
        assert!(s.dirs_first && s.sort_asc && s.sort_key == SortKey::Name);
        assert!(s.downloads_newest);
        for (g, (key, ..)) in search::SKIP_GROUPS.iter().enumerate() {
            assert!(s.skip_groups[g].iter().all(|&t| t == (*key != "search_skip_cloud")), "search leaves out all of {key} but cloud folders");
        }
        assert!(s.skip_hidden && s.skip_system);
    }

    #[test]
    fn network_drives_are_left_alone_unless_asked() {
        let mut s = Settings::defaults();
        assert!(s.nested_search && !s.nested_search_network, "subfolders are searched on local drives, not on servers");
        assert!(s.folder_sizes && !s.folder_sizes_network, "folder sizes are counted on local drives, not on servers");
        assert!(s.counts_size_of(Path::new(r"C:\Users")));
        // a share is a \\server path on Windows, and a mounted one, which Daleris is told about, elsewhere
        let share = if cfg!(windows) {
            PathBuf::from(r"\\fileserver\projects\2026")
        } else {
            crate::fsx::set_network_roots(vec![PathBuf::from("/mnt/fileserver")]);
            PathBuf::from("/mnt/fileserver/projects/2026")
        };
        assert!(!s.counts_size_of(&share));
        s.folder_sizes_network = true;
        assert!(s.counts_size_of(&share));
        s.folder_sizes = false;
        assert!(!s.counts_size_of(&share), "the main switch still decides");
    }

    #[test]
    fn a_fixed_search_list_adds_to_the_persons_own_and_stays_out_of_the_file() {
        let mut s = Settings::defaults();
        s.skip_names = vec!["Backup".into()];
        s.skip_patterns = vec![r"\.(key|pem)$".into()];
        let pol = policy::Policy { fixed: vec![(policy::SKIP_NAMES, "Payroll\nHR".into()), ("search_skip_dev", "1".into())], ..Default::default() };
        s.enforce(&pol);
        assert_eq!(s.skip_names, ["Backup"], "the person's own list stays as it was");
        assert!(s.skip_groups[2].iter().all(|t| *t), "a fixed group is set like any other value: all of it");
        let skip = s.search_skip(&pol);
        let dir = Path::new("x");
        assert!(skip.skips(dir, "payroll", fsx::A_DIR) && skip.skips(dir, "hr", fsx::A_DIR) && skip.skips(dir, "backup", fsx::A_DIR));
        let body = s.body();
        assert!(body.contains("search_skip_names=Backup\n") && !body.contains("Payroll"), "only the person's own items are saved");
        assert!(body.contains("search_skip_pattern=\\.(key|pem)$\n"), "a pattern gets a line of its own");
        s.skip_types = policy::items(policy::SKIP_TYPES, "*.ISO|bak").iter().filter_map(|t| search::file_type(t)).collect();
        assert_eq!(s.skip_types, [".iso", ".bak"]);
    }

    #[test]
    fn dotfiles_are_hidden_on_their_own_only_on_windows() {
        let s = Settings { hide_dotfiles: true, ..Settings::defaults() };
        assert_eq!(s.hides_dotfiles(), cfg!(windows), "on Linux and macOS, Show hidden items decides");
        assert!(!Settings { hide_dotfiles: false, ..Settings::defaults() }.hides_dotfiles());
    }

    #[test]
    #[cfg(windows)]
    fn drops_follow_explorers_rules() {
        let p = |s: &str| PathBuf::from(s);
        let files = [p(r"C:\Work\a.txt"), p(r"C:\Work\Plans")];
        assert_eq!(drop_plan(&files, &p(r"C:\Archive"), DropMode::Auto).map(|(op, _)| op), Ok(Op::Move), "the same drive moves");
        assert_eq!(drop_plan(&files, &p(r"D:\Backup"), DropMode::Auto).map(|(op, _)| op), Ok(Op::Copy), "another drive copies");
        assert_eq!(drop_plan(&files, &p(r"D:\Backup"), DropMode::Move).map(|(op, _)| op), Ok(Op::Move), "Shift moves anyway");
        assert_eq!(drop_plan(&files, &p(r"C:\Archive"), DropMode::Copy).map(|(op, _)| op), Ok(Op::Copy), "Ctrl copies anyway");
        assert_eq!(drop_plan(&files, &p(r"C:\Work"), DropMode::Auto).map(|(op, _)| op), Err(NoDrop::AlreadyThere));
        assert_eq!(drop_plan(&files, &p(r"C:\Work"), DropMode::Copy).map(|(op, _)| op), Ok(Op::Copy), "a copy next to the original is fine");
        assert_eq!(drop_plan(&[p(r"C:\Work\Plans")], &p(r"C:\Work\Plans\2026"), DropMode::Auto).map(|(op, _)| op), Err(NoDrop::IntoItself));
        let (_, kept) = drop_plan(&files, &p(r"C:\Work\Plans"), DropMode::Auto).unwrap();
        assert_eq!(kept, [p(r"C:\Work\a.txt")], "the folder dropped on itself stays where it is");
    }

    #[test]
    fn a_server_is_a_drive_of_its_own() {
        let p = |s: &str| PathBuf::from(s);
        let plan = |a: &str, b: &str| drop_plan(&[p(a)], &p(b), DropMode::Auto).map(|(op, _)| op);
        assert_eq!(plan("sftp://me@one/a/x", "sftp://me@one/b"), Ok(Op::Move));
        assert_eq!(plan("sftp://me@one/a/x", "sftp://me@two/b"), Ok(Op::Copy));
        assert_eq!(plan("sftp://me@one/a/x", "/tmp"), Ok(Op::Copy));
        assert_eq!(plan("/tmp/x", "sftp://me@one/a"), Ok(Op::Copy));
        assert_eq!(plan("sftp://me@one/a", "sftp://me@one/a/b"), Err(NoDrop::IntoItself));
    }

    #[test]
    fn servers_survive_the_settings_file() {
        let s = Settings::load_from(Some("version=1\nserver=NAS\tsftp://me@nas-in-the-settings/data\t\t\t1\nserver=nonsense\n".into()));
        assert_eq!(s.servers.len(), 1);
        assert!(s.body().contains("server=NAS\tsftp://me@nas-in-the-settings/data\t\t\t1\n"));
        assert_eq!(Loc::Dir(s.servers[0].at.clone()).title(), if crate::remote::place_name(&s.servers[0].at).is_some() { "NAS" } else { "data" });
    }

    #[test]
    fn an_old_settings_file_is_brought_up_to_date() {
        let old = Settings::load_from(Some("explorer_look=1\nexplorer_mica=0\ndensity=2\npin=/srv/work\n".into()));
        assert!(old.explorer && old.background == "solid" && old.density == 0, "its look is now the settings it stood for");
        assert!(old.sections.iter().any(|s| s.id == "quick" && s.pins.contains(&PathBuf::from("/srv/work"))), "its pins are Quick access's");
        let new = Settings::load_from(Some(format!("{SETTINGS_HEADER}version={}\nexplorer_look=1\npin=/srv/work\n", Settings::VERSION)));
        assert_eq!(new.explorer, Settings::defaults().explorer, "lines from before mean nothing in a newer file");
        assert!(!new.sections.iter().any(|s| s.pins.contains(&PathBuf::from("/srv/work"))));
    }

    #[test]
    fn saved_searches_survive_the_settings_file() {
        let line = "search1\tname=Bills\ttext=invoice\tin=/srv\tregex=1";
        let s = Settings::load_from(Some(format!("version=1\nsection=quick\t1\t0\tQuick access\nsearch={line}\nsearch={line}\nsearch=nonsense\n")));
        assert_eq!(s.searches.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Bills"], "each once");
        assert!(s.sections.iter().any(|s| s.id == saved_searches::SECTION && s.builtin() && !s.accepts_pins()), "an older file gets their section");
        assert_eq!(Settings::load_from(Some(s.body())).searches, s.searches);
    }

    #[test]
    fn a_policy_can_set_every_setting() {
        for (key, _) in Settings::defaults().value_lines() {
            assert!(policy::covers(key), "no policy sets {key}: add it to VALUES in policy.rs and to PolicyDefinitions/");
        }
    }
}

/// The size in pixels to fetch a Windows icon at for `rect`: Windows's own small icon size when it's close, as Explorer
/// uses for its lists and sidebar, so it's drawn as made; otherwise the size it's drawn at.
fn icon_px(ui: &Ui, rect: Rect) -> u32 {
    let ppp = ui.ctx().pixels_per_point();
    let want = (rect.width().max(rect.height()) * ppp).round();
    let small = (16.0 * ppp).round();
    let px = if (want - small) >= 0.0 && (want - small) <= 0.25 * small { small } else { want };
    px.clamp(16.0, 256.0) as u32
}

/// How often a Windows icon is asked for before the built-in one stays: over about four minutes, see `icon_retry_after`
const ICON_TRIES: u8 = 12;

/// Seconds after the `n`th failed try to ask again: 2, 4, 8, 16, then every 30.
fn icon_retry_after(n: u8) -> f64 {
    (2.0f64).powi(n.min(5) as i32).min(30.0)
}

/// The file's name, in lower case, in the key of its preview: `t:size:pack:path:changed`
fn name_in_key(key: &str) -> &str {
    let path = key.rsplit_once(':').map_or(key, |(p, _)| p);
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

/// Keys of icons asked of Windows, as opposed to thumbnails and icon packs.
fn is_system_icon_key(key: &str) -> bool {
    ["e:", "p:", "kf:", "dir|"].iter().any(|s| key.starts_with(s))
}
