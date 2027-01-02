//! What administrators manage. On Windows, Group Policy (GPO and GPP); on Linux and macOS, a file only they can change.
//!
//! Windows' fixed settings: `Software\Policies\Daleris`, machine first, then user. They always win
//! and are grayed out in the app. Default settings: the `Recommended` subkey below that, then
//! `Software\Daleris\Defaults` (for preferences). They apply until the person picks their
//! own value. Values use the names in `VALUES`; `PolicyDefinitions/README.txt` lists them for admins.

use std::sync::{Arc, Mutex, OnceLock, RwLock};

#[derive(Clone, Copy)]
enum Kind {
    Bool,
    /// a number from 0 up to this
    Max(u32),
    /// 0 details, 1 large icons
    View,
    Text,
    /// one of these words, in any case
    OneOf(&'static [&'static str]),
}

/// Which files keep their own icon when a pack draws the others: none, those that bring one, or also those with an app's.
pub const FILE_ICONS: &[&str] = &["pack", "own", "apps"];

/// With the Windows icons: whose icon a file gets that Windows has only a blank page for. Nobody's, or one of Daleris's packs.
pub const GAPS: &[&str] = &["off", "flat", "sheets", "phosphor"];

/// Where the window for file transfers comes up: over what's in front, in a corner of the screen, or not at all unless
/// something needs an answer.
pub const PLACES: &[&str] = &["float", "top_left", "top_right", "bottom_left", "bottom_right", "none"];
/// The buttons of Daleris's own title bar on Linux: the ones the desktop's windows have, all three, only Close, or none.
pub const BUTTONS: &[&str] = &["auto", "all", "close", "none"];

/// What a download from the browser shows: a small window from the start, the same only at the end, or nothing.
pub const DOWNLOAD_WINDOWS: &[&str] = &["start", "end", "none"];

/// How long a finished torrent is given to others: not at all, until as much was given as taken, or always.
pub const SHARES: &[&str] = &["off", "ratio", "always"];

/// When files show the badge for their topic: with large icons only, which is the default, always, not on the item
/// that's selected or pointed at, or never.
pub const BADGES: &[&str] = &["large", "always", "rest", "never"];

/// The look: Windows Explorer's or Daleris's own.
pub const LOOKS: &[&str] = &["explorer", "daleris"];
/// What's behind the window: a colour, Mica (Windows 11 only), or whatever is there.
pub const BACKGROUNDS: &[&str] = &["solid", "mica", "clear"];

/// Registry value name, settings file key, what it holds.
const VALUES: [(&str, &str, Kind); 130] = [
    ("ShowHiddenItems", "hidden", Kind::Bool),
    ("HideDotfiles", "hide_dots", Kind::Bool),
    ("Look", "look", Kind::OneOf(LOOKS)), // i18n-ignore: registry value name
    ("WindowBackground", "background", Kind::OneOf(BACKGROUNDS)),
    ("ExplorerMicaBar", "explorer_mica_bar", Kind::Bool),
    ("OpenNewDrives", "open_new_drives", Kind::Bool),
    ("StartNewWindow", "start_new_window", Kind::Bool),
    ("ShowIntroduction", "intro", Kind::Bool),
    ("ShareTransferNotes", "share_marks", Kind::Bool),
    ("KeepHistory", "history", Kind::Bool),
    ("HistoryDays", "history_days", Kind::Max(3650)),
    ("RememberRecent", "recents", Kind::Bool),
    ("DownloadsFolder", "downloads_folder", Kind::Text),
    ("DownloadsByType", "downloads_by_type", Kind::Bool),
    ("DownloadsAtOnce", "downloads_at_once", Kind::Max(10)),
    ("DownloadsConnections", "downloads_connections", Kind::Max(16)),
    ("DownloadsLimit", "downloads_limit", Kind::Max(104857600)),
    ("BrowserDownloads", "browser_downloads", Kind::Bool),
    ("DownloadWindow", "download_window", Kind::OneOf(DOWNLOAD_WINDOWS)),
    ("CheckDownloads", "check_downloads", Kind::Bool),
    ("SandboxInternet", "sandbox_network", Kind::Bool),
    ("TorrentsShare", "torrents_share", Kind::OneOf(SHARES)),
    ("TorrentsUploadLimit", "torrents_limit", Kind::Max(104857600)),
    ("TorrentsOpenPort", "torrents_upnp", Kind::Bool),
    ("TorrentsOpenLinks", "torrents_links", Kind::Bool),
    ("ShowGit", "git", Kind::Bool),
    ("GitMarks", "git_marks", Kind::Bool),
    ("GitBranch", "git_branch", Kind::Bool),
    ("GitHideIgnored", "git_hide_ignored", Kind::Bool),
    ("GitNetwork", "git_network", Kind::Bool),
    ("GitColumnMessage", "git_col_message", Kind::Bool),
    ("GitColumnAuthor", "git_col_author", Kind::Bool),
    ("GitColumnDate", "git_col_date", Kind::Bool),
    ("GitProjectsFolder", "git_projects", Kind::Text),
    ("GitProjectsSorted", "git_sorted", Kind::Bool),
    ("GitOpenClones", "git_open", Kind::Bool),
    ("GitFetch", "git_fetch", Kind::Bool),
    ("GitChangesStay", "git_stay", Kind::Bool),
    ("GitServers", "git_servers", Kind::Text),
    ("TransferWindow", "transfer_window", Kind::OneOf(PLACES)),
    ("TransferStatusBar", "transfer_bar", Kind::Bool),
    ("ActivityButton", "activity", Kind::Bool),
    ("DefaultSort", "sort_key", Kind::Text),
    ("DefaultSortAscending", "sort_asc", Kind::Bool),
    ("FoldersFirst", "dirs_first", Kind::Bool),
    ("DownloadsNewestFirst", "downloads_newest", Kind::Bool),
    ("ShowPreviewPane", "preview", Kind::Bool),
    ("ShowFileExtensions", "ext", Kind::Bool),
    ("DefaultView", "view", Kind::View),
    ("Theme", "theme", Kind::Max(2)), // i18n-ignore: registry value name
    ("AccentColor", "accent2", Kind::Max(7)),
    ("Language", "language", Kind::OneOf(&["system", "en", "de", "it"])), // i18n-ignore: registry value name
    ("IconPack", "iconpack", Kind::Text),
    ("FolderIcons", "folder_icons", Kind::Bool),
    ("FolderIconsWindows", "folder_pack", Kind::OneOf(GAPS)),
    ("SystemPlaceIcons", "system_places", Kind::Bool),
    ("FileIcons", "file_icons", Kind::OneOf(FILE_ICONS)),
    ("IconGaps", "icon_gaps", Kind::OneOf(GAPS)),
    ("TopicBadges", "badges", Kind::OneOf(BADGES)),
    ("AppIcon", "app_icon", Kind::OneOf(&["tempo", "tabs"])),
    ("RowHeight", "density", Kind::Max(2)),
    ("WindowButtons", "window_buttons", Kind::OneOf(BUTTONS)),
    ("Animations", "animations", Kind::OneOf(&crate::motion::CHOICES)), // i18n-ignore: registry value name
    ("WindowTransparency", "window_clear", Kind::Max(100)),
    ("WindowFrost", "window_frost", Kind::Bool),
    ("MenuTransparency", "menu_clear", Kind::Max(100)),
    ("MenusLikeWindow", "menu_match", Kind::Bool),
    ("MenuBlur", "menu_blur", Kind::Max(100)),
    ("ZoomDetails", "zoom_details", Kind::Max(300)),
    ("ZoomLargeIcons", "zoom_icons", Kind::Max(300)),
    ("CustomTitleBar", "title_custom", Kind::Bool),
    ("TitleBarLogo", "title_logo", Kind::Bool),
    ("TitleBarName", "title_name2", Kind::Bool),
    ("TitleBarSettingsButton", "title_gear", Kind::Bool),
    ("TitleBarDownloadsButton", "title_downloads", Kind::Bool),
    ("FactoryReset", "factory_reset", Kind::Bool),
    ("TitleBarBrandSettings", "title_brand_settings", Kind::Bool),
    ("ReopenTabs", "restore_tabs2", Kind::Bool),
    ("NewTabOpens", "new_tab", Kind::Text),
    ("NoTabs", "no_tabs", Kind::Bool),
    ("OpenArchives", "open_archives", Kind::Bool),
    ("TwoPanes", "two_panes", Kind::Bool),
    ("WindowsPropertiesDialog", "native_props", Kind::Bool),
    ("FolderSizes", "folder_sizes", Kind::Bool),
    ("FolderSizesNetwork", "folder_sizes_network", Kind::Bool),
    ("SearchSubfolders", "nested_search", Kind::Bool),
    ("SearchNetworkSubfolders", "nested_search_network", Kind::Bool),
    ("SearchInsideFiles", "search_inside", Kind::Bool),
    ("SearchRegex", "regex_search", Kind::Bool),
    ("SearchHideSubfolders", "search_hide_sub", Kind::Bool),
    ("SearchHideInsideFiles", "search_hide_inside", Kind::Bool),
    ("SearchHideRegex", "search_hide_regex", Kind::Bool),
    ("SearchHideHelp", "search_hide_help", Kind::Bool),
    ("SearchSkipAppData", "search_skip_appdata", Kind::Bool),
    ("SearchSkipWindows", "search_skip_windows", Kind::Bool),
    ("SearchSkipDeveloperFiles", "search_skip_dev", Kind::Bool),
    ("SearchSkipCloudFolders", "search_skip_cloud", Kind::Bool),
    ("SearchSkipTempFiles", "search_skip_temp", Kind::Bool),
    ("SearchSkipProgramParts", "search_skip_parts", Kind::Bool),
    ("SearchSkipHidden", "search_skip_hidden", Kind::Bool),
    ("SearchSkipSystem", "search_skip_system", Kind::Bool),
    ("SearchSkipFolders", SKIP_FOLDERS, Kind::Text),
    ("SearchSkipFolderNames", SKIP_NAMES, Kind::Text),
    ("SearchSkipFileTypes", SKIP_TYPES, Kind::Text),
    ("SearchSkipPatterns", SKIP_PATTERNS, Kind::Text),
    ("AutomaticUpdates", "auto_update", Kind::Bool),
    ("RibbonLeft", "rleft", Kind::Text),
    ("RibbonRight", "rright", Kind::Text),
    ("RibbonHidden", "rhide", Kind::Text),
    ("RibbonColours", "ribbon_colours", Kind::Bool),
    ("SidebarHiddenSections", SIDEBAR_HIDDEN, Kind::Text),
    ("SidebarPins", SIDEBAR_PINS, Kind::Text),
    ("SidebarOrder", SIDEBAR_ORDER, Kind::Text),
    ("ContextMenuHidden", MENU_HIDDEN, Kind::Text),
    ("ContextMenuMoreOptions", MENU_MORE, Kind::Text),
    ("ContextMenuOrder", MENU_ORDER, Kind::Text),
    ("ContextMenuGroups", MENU_GROUPS, Kind::Text),
    ("ContextMenuIcons", MENU_ICONS, Kind::Text),
    ("CustomCommands", COMMANDS, Kind::Text),
    ("KeyboardShortcuts", SHORTCUTS, Kind::Text),
    ("ExplorerOpenFolders", "exp_folders", Kind::Bool),
    ("ExplorerWinE", "exp_win_e", Kind::Bool),
    ("ExplorerWinEHook", "exp_win_e_hook", Kind::Bool),
    ("ExplorerSelectFile", "exp_select", Kind::Bool),
    ("ExplorerSingleWindow", "exp_single", Kind::Bool),
    ("ExplorerFileDialogs", "exp_dialogs", Kind::Bool),
    ("ExplorerDialogJump", "exp_jump", Kind::Bool),
    ("ExplorerDialogLog", "exp_dialog_log", Kind::Bool),
    ("ExplorerReadyWindow", "exp_ready", Kind::Bool),
    ("ExplorerDialogExclusions", "exp_exclude", Kind::Text),
];

const SIDEBAR_HIDDEN: &str = "sidebar_hidden";
// Settings with a form of their own, which policies set as text: see the helpers further down.
pub const SIDEBAR_PINS: &str = "sidebar_pins";
pub const SIDEBAR_ORDER: &str = "sidebar_order";
pub const MENU_HIDDEN: &str = "menu_hidden";
pub const MENU_MORE: &str = "menu_more";
pub const MENU_ORDER: &str = "menu_order";
pub const MENU_GROUPS: &str = "menu_groups";
/// one line per icon. A fixed one is for the item it names, and the person can still give others theirs
pub const MENU_ICONS: &str = "menu_icons";
pub const COMMANDS: &str = "custom_commands";
/// one line per command, as in the settings file. A fixed one is for the command it names, like an icon
pub const SHORTCUTS: &str = "shortcuts";
// What search never finds. A fixed list adds to the person's own instead of replacing it.
pub const SKIP_FOLDERS: &str = "search_skip_folders";
pub const SKIP_NAMES: &str = "search_skip_names";
pub const SKIP_TYPES: &str = "search_skip_types";
/// one settings file line per pattern, as a pattern can hold `|`
pub const SKIP_PATTERNS: &str = "search_skip_pattern";

/// Is this settings file key a list an administrator adds to, rather than one they set?
pub fn adds_to_own(key: &str) -> bool {
    matches!(key, SKIP_FOLDERS | SKIP_NAMES | SKIP_TYPES | SKIP_PATTERNS | MENU_ICONS | SHORTCUTS)
}

/// A list policy's items: one per line, and for all but patterns, icons and shortcuts also separated by `|`.
pub fn items(key: &str, text: &str) -> Vec<String> {
    let split: &[char] = if matches!(key, SKIP_PATTERNS | MENU_ICONS | SHORTCUTS) { &['\n'] } else { &['\n', '|'] };
    text.split(split).map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect()
}

#[derive(Default, Clone, PartialEq)]
pub struct Policy {
    /// (settings file key, value) that always apply
    pub fixed: Vec<(&'static str, String)>,
    /// (settings file key, value) used until the person picks their own
    pub recommended: Vec<(&'static str, String)>,
    pub lock_ribbon: bool,
    pub lock_sidebar: bool,
    pub lock_menu: bool,
    pub no_custom_commands: bool,
    /// no looking for updates at all: the administrator deploys new versions
    pub no_updates: bool,
    /// no torrents at all: none runs, and nothing offers one
    pub no_torrents: bool,
}

impl Policy {
    /// Can the person not change this settings file key?
    pub fn is_fixed(&self, key: &str) -> bool {
        // the person can still add to a list the administrator adds to
        (self.fixed.iter().any(|(k, _)| *k == key) && !adds_to_own(key))
            || (self.lock_ribbon && matches!(key, "rleft" | "rright" | "rhide"))
            // the settings file's own lines for sidebar pins
            || (key == "spin" && self.has_fixed(SIDEBAR_PINS))
    }

    pub fn has_fixed(&self, key: &str) -> bool {
        self.fixed.iter().any(|(k, _)| *k == key)
    }

    /// Is anything in the app managed?
    pub fn any_fixed(&self) -> bool {
        !self.fixed.is_empty() || self.lock_ribbon || self.lock_sidebar || self.lock_menu || self.no_custom_commands || self.no_updates || self.no_torrents
    }

    /// The value a policy fixes for this settings file key.
    pub fn fixed_value(&self, key: &str) -> Option<&str> {
        self.fixed.iter().find(|(k, _)| *k == key).map(|(_, v)| v.as_str())
    }

    /// The items an administrator adds to a list, on top of the person's own.
    pub fn fixed_items(&self, key: &str) -> Vec<String> {
        self.fixed_value(key).map_or_else(Vec::new, |v| items(key, v))
    }

    /// The default a policy sets for this settings file key.
    pub fn recommended_value(&self, key: &str) -> Option<&str> {
        self.recommended.iter().find(|(k, _)| *k == key).map(|(_, v)| v.as_str())
    }

    pub fn ribbon_locked(&self) -> bool {
        self.is_fixed("rleft") || self.is_fixed("rright") || self.is_fixed("rhide")
    }

    pub fn sidebar_locked(&self) -> bool {
        self.lock_sidebar || self.has_fixed(SIDEBAR_HIDDEN) || self.has_fixed(SIDEBAR_PINS) || self.has_fixed(SIDEBAR_ORDER)
    }

    /// Can the person not rearrange the right-click menu?
    pub fn menu_locked(&self) -> bool {
        self.lock_menu || [MENU_HIDDEN, MENU_MORE, MENU_ORDER, MENU_GROUPS].iter().any(|k| self.has_fixed(k))
    }

    /// Where a policy puts a right-click menu item, if anywhere: what's fixed, or failing that the default.
    /// A fixed list leaves every item it doesn't name where Daleris puts it.
    pub fn menu_place(&self, key: &str, fixed: bool) -> Option<&'static str> {
        let value = |k| if fixed { self.fixed_value(k) } else { self.recommended_value(k) };
        let names = |k| value(k).is_some_and(|v| list(v).iter().any(|x| x == key));
        if names(MENU_HIDDEN) {
            Some("hide")
        } else if names(MENU_MORE) {
            Some("more")
        } else if fixed && (self.has_fixed(MENU_HIDDEN) || self.has_fixed(MENU_MORE)) {
            Some("default")
        } else {
            None
        }
    }

    /// Sidebar sections that policy always hides.
    pub fn section_hidden(&self, id: &str) -> bool {
        self.fixed.iter().any(|(k, v)| *k == SIDEBAR_HIDDEN && v.split('|').any(|s| s.trim() == id))
    }

    /// Sidebar sections hidden by default the first time the app runs.
    pub fn section_hidden_by_default(&self, id: &str) -> bool {
        self.recommended.iter().any(|(k, v)| *k == SIDEBAR_HIDDEN && v.split('|').any(|s| s.trim() == id))
    }
}

fn slot() -> &'static RwLock<Arc<Policy>> {
    static SLOT: OnceLock<RwLock<Arc<Policy>>> = OnceLock::new();
    SLOT.get_or_init(|| RwLock::new(Arc::new(read())))
}

/// One that came while the window is open. It isn't in force before the window has brought the person's own settings to
/// safety, see `App::sync_settings`.
static NEXT: Mutex<Option<Policy>> = Mutex::new(None);

#[cfg(test)]
thread_local! {
    /// The policy in force for the test that sets it, and for no other.
    pub static HERE: std::cell::RefCell<Option<Arc<Policy>>> = const { std::cell::RefCell::new(None) };
}

pub fn current() -> Arc<Policy> {
    #[cfg(test)]
    if let Some(p) = HERE.with_borrow(Clone::clone) {
        return p;
    }
    slot().read().unwrap().clone()
}

pub fn is_fixed(key: &str) -> bool {
    current().is_fixed(key)
}

/// Is there another policy than the one in force?
pub fn next_waits() -> bool {
    NEXT.lock().unwrap().is_some()
}

/// Puts it in force.
pub fn take_next() {
    if let Some(p) = NEXT.lock().unwrap().take() {
        *slot().write().unwrap() = Arc::new(p);
    }
}

/// Pick up `gpupdate` and new policies while running: check now and then.
pub fn watch(ctx: eframe::egui::Context) {
    let every = std::env::var("DALERIS_TEST_POLICY_POLL_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(30_000);
    let _ = std::thread::Builder::new().name("policy".into()).spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_millis(every));
        let next = Some(read()).filter(|p| *p != *current());
        let there = next.is_some();
        *NEXT.lock().unwrap() = next;
        if there {
            ctx.request_repaint();
        }
    });
}

/// Reads it again and goes by it at once, for a process that only reads the settings.
pub fn look_again() {
    *slot().write().unwrap() = Arc::new(read());
}

/// What policies up to 0.0.9 say about the look, in several values, as the one there is now.
fn from_before(name: &str, value: impl Fn(&str) -> Option<String>) -> Option<String> {
    let on = |n: &str| value(n).and_then(|v| v.trim().parse::<u32>().ok()).map(|v| v != 0);
    let now = match name {
        "Look" => match (on("ExplorerColours"), on("ExplorerLines")) { // i18n-ignore: registry value name
            (Some(true), _) | (_, Some(true)) => "explorer",
            (Some(false), Some(false)) => "daleris",
            _ => return None,
        },
        "WindowBackground" => if on("ExplorerMica")? { "mica" } else { "solid" },
        _ => return None,
    };
    Some(now.into())
}

/// Builds the policy from where it's kept: what's fixed under a value name, and what's a default.
fn build(fixed: impl Fn(&str) -> Option<String>, default: impl Fn(&str) -> Option<String>) -> Policy {
    let mut p = Policy::default();
    for (name, key, kind) in VALUES {
        if let Some(v) = fixed(name).or_else(|| from_before(name, &fixed)).and_then(|raw| to_setting(kind, raw)) {
            p.fixed.push((key, v));
        }
        if let Some(v) = default(name).or_else(|| from_before(name, &default)).and_then(|raw| to_setting(kind, raw)) {
            p.recommended.push((key, v));
        }
    }
    let on = |name: &str| fixed(name).is_some_and(|v| v.trim() != "0" && !v.trim().is_empty());
    p.lock_ribbon = on("LockRibbon");
    p.lock_sidebar = on("LockSidebar");
    p.lock_menu = on("LockContextMenu");
    p.no_custom_commands = on("DisableCustomCommands");
    p.no_updates = on("DisableUpdates");
    p.no_torrents = on("DisableTorrents");
    p
}

#[cfg(not(windows))]
const POLICY_FILE: &str = if cfg!(target_os = "macos") { "/Library/Application Support/Daleris/policy.conf" } else { "/etc/daleris/policy.conf" }; // i18n-ignore: file path

#[cfg(not(windows))]
fn read() -> Policy {
    let mut texts: Vec<String> = admin_file(POLICY_FILE).into_iter().collect();
    // test hook: another file after the real one, so it can only add to a policy, never overrule it
    texts.extend(std::env::var("DALERIS_TEST_POLICY_FILE").ok().and_then(|p| std::fs::read_to_string(p).ok()));
    let files: Vec<_> = texts.iter().map(|text| parse_file(text)).collect();
    build(|name| files.iter().find_map(|(fixed, _)| value_of(fixed, name)), |name| files.iter().find_map(|(_, default)| value_of(default, name)))
}

/// The policy file's text, if only an administrator can have written it: owned by root and writable by no one else.
/// Anything else is ignored, so a policy can't be planted.
#[cfg(not(windows))]
fn admin_file(path: &str) -> Option<String> {
    use std::io::Read;
    use std::os::unix::fs::MetadataExt;
    use std::sync::atomic::{AtomicBool, Ordering};
    // checked on the file opened, so it can't be swapped in between
    let mut f = std::fs::File::open(path).ok()?;
    let meta = f.metadata().ok()?;
    if !only_root_writes(meta.uid(), meta.mode()) {
        static TOLD: AtomicBool = AtomicBool::new(false);
        if !TOLD.swap(true, Ordering::Relaxed) {
            log::warn!("{path} is ignored: it must belong to root and be writable by no one else");
        }
        return None;
    }
    let mut text = String::new();
    f.read_to_string(&mut text).ok()?;
    Some(text)
}

#[cfg(any(not(windows), test))]
fn only_root_writes(uid: u32, mode: u32) -> bool {
    uid == 0 && mode & 0o022 == 0
}

/// A value from the policy file. A list takes a line per item, so its lines are joined, one item per line.
#[cfg(any(not(windows), test))]
fn value_of(lines: &[(String, String)], name: &str) -> Option<String> {
    let mut found = lines.iter().filter(|(k, _)| k == name).map(|(_, v)| v.as_str());
    let first = found.next()?;
    let list = VALUES.iter().any(|(n, k, _)| *n == name && adds_to_own(k));
    Some(if list { std::iter::once(first).chain(found).collect::<Vec<_>>().join("\n") } else { first.to_string() })
}

/// `Name=value` lines, as (fixed, default). Lines after `[Recommended]` are defaults, and `[Fixed]` goes back.
#[cfg(any(not(windows), test))]
#[allow(clippy::type_complexity)]
fn parse_file(text: &str) -> (Vec<(String, String)>, Vec<(String, String)>) {
    let (mut fixed, mut default) = (Vec::new(), Vec::new());
    let mut defaults = false;
    for line in text.lines().map(str::trim) {
        match line {
            "[Fixed]" => defaults = false,
            "[Recommended]" => defaults = true,
            _ if line.starts_with('#') => {}
            _ => {
                if let Some((k, v)) = line.split_once('=') {
                    let entry = (k.trim().to_string(), v.trim().to_string());
                    if defaults {
                        default.push(entry)
                    } else {
                        fixed.push(entry)
                    }
                }
            }
        }
    }
    (fixed, default)
}

#[cfg(windows)]
fn read() -> Policy {
    use windows::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    const POLICY: &str = r"Software\Policies\Daleris";
    const RECOMMENDED: &str = r"Software\Policies\Daleris\Recommended";
    const DEFAULTS: &str = r"Software\Daleris\Defaults";
    let mut fixed_at: Vec<(HKEY, String)> = vec![(HKEY_LOCAL_MACHINE, POLICY.into()), (HKEY_CURRENT_USER, POLICY.into())];
    let mut default_at: Vec<(HKEY, String)> = vec![
        (HKEY_LOCAL_MACHINE, RECOMMENDED.into()),
        (HKEY_CURRENT_USER, RECOMMENDED.into()),
        (HKEY_LOCAL_MACHINE, DEFAULTS.into()),
        (HKEY_CURRENT_USER, DEFAULTS.into()),
    ];
    // test hook: extra keys after the real ones, so it can only add to a policy, never overrule it
    if let Ok(test) = std::env::var("DALERIS_TEST_POLICY_KEY") {
        fixed_at.push((HKEY_CURRENT_USER, test.clone()));
        default_at.push((HKEY_CURRENT_USER, format!(r"{test}\Recommended")));
        default_at.push((HKEY_CURRENT_USER, format!(r"{test}\Defaults")));
    }
    let first = |at: &[(HKEY, String)], name: &str| at.iter().find_map(|(root, key)| reg_value(*root, key, name));
    build(|name| first(&fixed_at, name), |name| first(&default_at, name))
}

// ---------------------------------------------------------------- settings with a form of their own, as text

/// Items separated by `|`, without blanks.
pub fn list(text: &str) -> Vec<String> {
    text.split('|').map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect()
}

/// `%NAME%` replaced by that environment variable, and on Linux and macOS a leading `~` by the home folder.
pub fn expand(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%').and_then(|end| std::env::var(&after[..end]).ok().map(|v| (end, v))) {
            Some((end, value)) => {
                out.push_str(&value);
                rest = &after[end + 1..];
            }
            None => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    if cfg!(not(windows)) {
        if let (Some(tail), Some(home)) = (out.strip_prefix('~'), std::env::var_os("HOME")) {
            if tail.is_empty() || tail.starts_with('/') {
                return format!("{}{tail}", home.to_string_lossy());
            }
        }
    }
    out
}

/// Sidebar pins: `section>folder` items, or just `folder` for Quick access.
pub fn pins(text: &str) -> Vec<(String, std::path::PathBuf)> {
    list(text)
        .iter()
        .map(|item| match item.split_once('>') {
            Some((section, path)) => (section.trim().to_string(), std::path::PathBuf::from(expand(path.trim()))),
            None => ("quick".to_string(), std::path::PathBuf::from(expand(item))),
        })
        .filter(|(_, p)| !p.as_os_str().is_empty())
        .collect()
}

/// Groups of the right-click menu: `name>item>item` for each.
pub fn menu_groups(text: &str) -> Vec<(String, Vec<String>)> {
    list(text)
        .iter()
        .filter_map(|group| {
            let mut parts = group.split('>').map(str::trim).filter(|s| !s.is_empty()).map(String::from);
            let name = parts.next().filter(|_| !group.starts_with('>'))?;
            Some((name, parts.collect::<Vec<_>>())).filter(|(_, items)| !items.is_empty())
        })
        .collect()
}

/// Icons for the right-click menu: `item>icon` on each line, the icon being the name of one of Daleris's or an SVG.
pub fn menu_icons(text: &str) -> Vec<(String, String)> {
    items(MENU_ICONS, text).iter().filter_map(|l| l.split_once('>')).map(|(key, icon)| (key.trim().to_lowercase(), icon.trim().to_string())).filter(|(key, _)| !key.is_empty()).collect()
}

/// Custom commands: `name>command` items, or `name>which items>command`, where which items is all, files, folders,
/// background or ext:jpg,png.
pub fn commands(text: &str) -> Vec<(String, String, String)> {
    list(text)
        .iter()
        .filter_map(|item| {
            let parts: Vec<&str> = item.splitn(3, '>').map(str::trim).collect();
            match parts.as_slice() {
                [name, command] => Some((name.to_string(), "all".to_string(), command.to_string())),
                [name, applies, command] => Some((name.to_string(), applies.to_string(), command.to_string())),
                _ => None,
            }
        })
        .filter(|(name, _, command)| !name.is_empty() && !command.is_empty())
        .collect()
}

/// A policy's text as the text the settings file would hold, if it is valid.
fn to_setting(kind: Kind, raw: String) -> Option<String> {
    let num = || raw.trim().parse::<u32>().ok();
    match kind {
        Kind::Bool => num().map(|n| if n != 0 { "1".to_string() } else { "0".to_string() }),
        Kind::Max(max) => num().filter(|n| *n <= max).map(|n| n.to_string()),
        Kind::View => match num() {
            Some(0) => Some("details".into()),
            Some(1) => Some("icons".into()),
            _ => None,
        },
        Kind::OneOf(words) => {
            let w = raw.trim().to_ascii_lowercase();
            words.contains(&w.as_str()).then_some(w)
        }
        Kind::Text => Some(raw),
    }
}

/// A DWORD or string value as text (preferences can write either). A multi-string value comes back one item per line.
#[cfg(windows)]
fn reg_value(root: windows::Win32::System::Registry::HKEY, key: &str, name: &str) -> Option<String> {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::*;
    let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let (key, name) = (wide(key), wide(name));
    // room for a long list of folders or patterns
    let mut buf = vec![0u16; 32 * 1024];
    let mut len = (buf.len() * 2) as u32;
    let mut ty = REG_VALUE_TYPE(0);
    let mut get = |buf: &mut Vec<u16>, len: &mut u32| unsafe {
        RegGetValueW(root, PCWSTR(key.as_ptr()), PCWSTR(name.as_ptr()), RRF_RT_REG_DWORD | RRF_RT_REG_SZ | RRF_RT_REG_MULTI_SZ, Some(&mut ty), Some(buf.as_mut_ptr() as *mut _), Some(len))
    };
    let mut rc = get(&mut buf, &mut len);
    // many icons can take more: `len` says how much, and a value has 1 MB at most
    if rc == windows::Win32::Foundation::ERROR_MORE_DATA && len <= 1024 * 1024 {
        buf.resize(len as usize / 2 + 2, 0);
        len = (buf.len() * 2) as u32;
        rc = get(&mut buf, &mut len);
    }
    if rc.is_err() {
        return None;
    }
    if ty == REG_DWORD {
        return Some((buf[0] as u32 | (buf[1] as u32) << 16).to_string());
    }
    let chars = (len as usize / 2).min(buf.len());
    let text = String::from_utf16_lossy(&buf[..chars]);
    if ty == REG_MULTI_SZ {
        return Some(text.split('\0').filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n"));
    }
    Some(text.trim_end_matches('\0').to_string())
}

/// Is this settings file key one a policy can set?
#[cfg(test)]
pub fn covers(key: &str) -> bool {
    VALUES.iter().any(|(_, k, _)| *k == key)
}

/// The value name a settings file key goes by.
#[cfg(test)]
pub fn name_of(key: &str) -> Option<&'static str> {
    VALUES.iter().find(|(_, k, _)| *k == key).map(|(n, _, _)| *n)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ADMX: &str = include_str!("../PolicyDefinitions/Daleris.admx");
    const LOCKS: [&str; 6] = ["LockRibbon", "LockSidebar", "LockContextMenu", "DisableCustomCommands", "DisableUpdates", "DisableTorrents"];

    #[test]
    fn the_templates_offer_every_value_as_fixed_and_as_default() {
        for (name, _, _) in VALUES {
            assert!(ADMX.contains(&format!(r#"name="Fixed_{name}""#)), "no fixed policy for {name}");
            assert!(ADMX.contains(&format!(r#"name="Rec_{name}""#)), "no default policy for {name}");
        }
        for name in LOCKS {
            assert!(ADMX.contains(&format!(r#"<policy name="{name}""#)), "no policy for {name}");
        }
    }

    /// Each policy in the templates writes where `read` looks, under the value name the code reads, and the templates
    /// hold nothing the code doesn't read.
    #[test]
    fn the_templates_write_what_the_code_reads() {
        let attr = |text: &str, name: &str| text.split(&format!(r#"{name}=""#)).nth(1).map(|s| s[..s.find('"').unwrap()].to_string());
        let policies: Vec<&str> = ADMX.split("<policy name=").skip(1).map(|s| &s[..s.find("</policy>").unwrap()]).collect();
        assert_eq!(policies.len(), 2 * VALUES.len() + LOCKS.len());
        for block in policies {
            let policy = attr(&format!("name={block}"), "name").unwrap();
            let (key, value) = match policy.split_once('_') {
                Some(("Fixed", v)) => (r"Software\Policies\Daleris", v),
                Some(("Rec", v)) => (r"Software\Policies\Daleris\Recommended", v),
                _ => (r"Software\Policies\Daleris", policy.as_str()),
            };
            assert!(VALUES.iter().any(|(n, _, _)| *n == value) || LOCKS.contains(&value), "the code doesn't read {policy}");
            assert_eq!(attr(block, "key").as_deref(), Some(key), "{policy} is written somewhere else");
            let names: Vec<String> = block.split(r#"valueName=""#).skip(1).map(|s| s[..s.find('"').unwrap()].to_string()).collect();
            assert!(!names.is_empty() && names.iter().all(|n| n == value), "{policy} writes {names:?}, the code reads {value}");
        }
    }

    #[test]
    fn the_templates_name_everything_they_use_in_every_language() {
        let en = include_str!("../PolicyDefinitions/en-US/Daleris.adml");
        let de = include_str!("../PolicyDefinitions/de-DE/Daleris.adml");
        let it = include_str!("../PolicyDefinitions/it-IT/Daleris.adml");
        for (name, text) in [("admx", ADMX), ("en-US", en), ("de-DE", de), ("it-IT", it)] {
            // Windows takes none of it when a single character is wrong
            if let Err(e) = resvg::usvg::roxmltree::Document::parse(text.trim_start_matches('\u{feff}')) {
                panic!("{name} isn't valid XML: {e}");
            }
        }
        for (from, to) in [("$(string.", r#"<string id=""#), ("$(presentation.", r#"<presentation id=""#)] {
            for used in ADMX.split(from).skip(1).map(|s| &s[..s.find(')').unwrap()]) {
                for (language, text) in [("en-US", en), ("de-DE", de), ("it-IT", it)] {
                    assert!(text.contains(&format!(r#"{to}{used}""#)), "{language} has no {used}");
                }
            }
        }
        for used in ADMX.split(r#"<parentCategory ref=""#).skip(1).map(|s| &s[..s.find('"').unwrap()]) {
            assert!(ADMX.contains(&format!(r#"<category name="{used}""#)), "there's no category {used}");
        }
        // and nothing more: the three hold the same strings, none left over from a policy that's gone
        let ids = |text: &str| -> std::collections::BTreeSet<String> {
            [r#"<string id=""#, r#"<presentation id=""#].iter().flat_map(|to| text.split(to).skip(1).map(|s| s[..s.find('"').unwrap()].to_string())).collect()
        };
        let used = ids(&ADMX.replace("$(string.", r#"<string id=""#).replace("$(presentation.", r#"<presentation id=""#).replace(')', "\""));
        for (language, text) in [("en-US", en), ("de-DE", de), ("it-IT", it)] {
            let unused: Vec<_> = ids(text).difference(&used).cloned().collect();
            assert!(unused.is_empty(), "{language} holds strings no policy uses: {unused:?}");
        }
    }

    #[test]
    fn the_admin_guide_lists_every_value() {
        let guide = include_str!("../PolicyDefinitions/README.txt");
        for name in VALUES.iter().map(|(name, _, _)| *name).chain(LOCKS) {
            assert!(guide.contains(name), "PolicyDefinitions/README.txt doesn't mention {name}");
        }
    }

    #[test]
    fn policies_from_before_the_look_was_one_setting_still_count() {
        let look = |text: &str| {
            let (fixed, default) = parse_file(text);
            let p = build(|name| value_of(&fixed, name), |name| value_of(&default, name));
            (p.fixed_value("look").map(String::from), p.fixed_value("background").map(String::from), p.recommended_value("look").map(String::from))
        };
        let s = |v: &str| Some(v.to_string());
        assert_eq!(look("ExplorerColours=1\nExplorerMica=0\n"), (s("explorer"), s("solid"), None));
        assert_eq!(look("ExplorerColours=0\nExplorerLines=0\nExplorerMica=1\n"), (s("daleris"), s("mica"), None));
        assert_eq!(look("ExplorerColours=0\nTheme=1\n"), (None, None, None), "this one was for the theme to count, which it does now");
        assert_eq!(look("Look=daleris\nExplorerColours=1\n[Recommended]\nExplorerLines=1\n"), (s("daleris"), None, s("explorer")), "today's name goes first");
    }

    #[test]
    fn pins_and_commands_are_read_from_text() {
        let p = pins(" C:\\Users\\%CARGO_PKG_NAME%\\Work | network>\\\\server\\share ||");
        assert_eq!(p, [("quick".to_string(), "C:\\Users\\daleris\\Work".into()), ("network".to_string(), "\\\\server\\share".into())]);
        assert_eq!(expand("%NOT_SET_ANYWHERE%\\x"), "%NOT_SET_ANYWHERE%\\x", "an unknown variable stays as written");
        let c = commands("Edit>code \"{path}\" | Resize>ext:jpg,png>magick {path} -resize 50% | nonsense | >empty");
        assert_eq!(c, [("Edit".to_string(), "all".to_string(), "code \"{path}\"".to_string()), ("Resize".to_string(), "ext:jpg,png".to_string(), "magick {path} -resize 50%".to_string())]);
    }

    #[test]
    fn menu_groups_are_read_from_text() {
        let g = menu_groups(" Rotate > v:rotate90 > sep > v:rotate270 | Alone | >app:zip | Pack>app:zip> ");
        let own = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(g, [("Rotate".to_string(), own(&["v:rotate90", "sep", "v:rotate270"])), ("Pack".to_string(), own(&["app:zip"]))]);
        assert!(Policy { fixed: vec![(MENU_GROUPS, "Pack>app:zip".into())], ..Default::default() }.menu_locked());
    }

    #[test]
    fn menu_icons_take_a_line_each() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path id="a|b" d="M0 0h9v9z"/></svg>"##;
        let (fixed, default) = parse_file(&format!("ContextMenuIcons=custom:Resize = 50%>{svg}\nContextMenuIcons = group:rotate > rotateright\nContextMenuIcons=nonsense\n[Recommended]\nContextMenuIcons=group:rotate>star\n"));
        let p = build(|name| value_of(&fixed, name), |name| value_of(&default, name));
        assert_eq!(menu_icons(p.fixed_value(MENU_ICONS).unwrap()), [("custom:resize = 50%".to_string(), svg.to_string()), ("group:rotate".to_string(), "rotateright".to_string())]);
        assert_eq!(menu_icons(p.recommended_value(MENU_ICONS).unwrap()), [("group:rotate".to_string(), "star".to_string())]);
        assert!(!p.menu_locked() && !p.is_fixed(MENU_ICONS), "an icon leaves the rest of the menu open");
    }

    #[test]
    fn menu_items_go_where_the_policy_puts_them() {
        let p = Policy { fixed: vec![(MENU_HIDDEN, "app:terminal|v:open".into())], recommended: vec![(MENU_MORE, "app:sort".into())], ..Default::default() };
        assert_eq!(p.menu_place("v:open", true), Some("hide"));
        assert_eq!(p.menu_place("app:newtab", true), Some("default"), "a fixed list sets the whole menu");
        assert_eq!(p.menu_place("app:sort", false), Some("more"));
        assert_eq!(p.menu_place("app:newtab", false), None);
        assert!(p.menu_locked());
        assert!(!Policy { recommended: vec![(MENU_HIDDEN, "app:sort".into())], ..Default::default() }.menu_locked(), "a default leaves it open");
        assert!(Policy { fixed: vec![(SIDEBAR_PINS, "C:\\x".into())], ..Default::default() }.is_fixed("spin"));
    }

    #[test]
    fn a_policy_file_counts_only_when_only_root_can_change_it() {
        assert!(only_root_writes(0, 0o100644));
        assert!(only_root_writes(0, 0o100600));
        assert!(!only_root_writes(1000, 0o100644), "someone else's file");
        assert!(!only_root_writes(0, 0o100664), "writable by its group");
        assert!(!only_root_writes(0, 0o100646), "writable by anyone");
    }

    #[test]
    #[cfg(unix)]
    fn a_policy_file_anyone_could_have_written_is_ignored() {
        use std::os::unix::fs::PermissionsExt;
        let file = std::env::temp_dir().join(format!("daleris-policy-{}.conf", std::process::id()));
        std::fs::write(&file, "DisableUpdates=1\n").unwrap();
        let path = file.to_str().unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o666)).unwrap();
        assert_eq!(admin_file(path), None);
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        // only a test run as root makes a file root's
        assert_eq!(admin_file(path).is_some(), unsafe { libc::geteuid() } == 0);
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn a_policy_file_is_read() {
        let (fixed, default) = parse_file("# a comment\nAutomaticUpdates = 0\nnonsense\n[Recommended]\nTheme=2\n[Fixed]\nDisableUpdates=1\n");
        assert_eq!(fixed, [("AutomaticUpdates".to_string(), "0".to_string()), ("DisableUpdates".to_string(), "1".to_string())]);
        assert_eq!(default, [("Theme".to_string(), "2".to_string())]);
    }

    #[test]
    fn search_lists_are_read_from_lines_and_pipes() {
        assert_eq!(items(SKIP_NAMES, "node_modules | .git\nbuild\n\n"), ["node_modules", ".git", "build"]);
        assert_eq!(items(SKIP_PATTERNS, r"\.(key|pem)$"), [r"\.(key|pem)$"], "a pattern keeps its |");
        let (fixed, default) = parse_file("SearchSkipPatterns=\\\\Payroll\\\\\nSearchSkipPatterns=\\.pfx$\nTheme=1\nTheme=2\n[Recommended]\nSearchSkipFileTypes=iso\n");
        assert_eq!(value_of(&fixed, "SearchSkipPatterns").as_deref(), Some("\\\\Payroll\\\\\n\\.pfx$"), "a line per item");
        assert_eq!(value_of(&fixed, "Theme").as_deref(), Some("1"), "anything else: the first line");
        assert_eq!(value_of(&default, "SearchSkipFileTypes").as_deref(), Some("iso"));
    }

    #[test]
    fn a_fixed_search_list_adds_to_the_persons_own() {
        let p = build(|name| (name == "SearchSkipFolderNames").then(|| "Payroll|HR".to_string()), |_| None);
        assert_eq!(p.fixed_items(SKIP_NAMES), ["Payroll", "HR"]);
        assert!(!p.is_fixed(SKIP_NAMES), "the person can still add their own");
        assert!(p.any_fixed());
    }

    #[test]
    fn values_that_make_no_sense_are_ignored() {
        let p = build(|name| ["Theme", "RowHeight", "AutomaticUpdates"].contains(&name).then(|| "9".to_string()), |_| None);
        assert_eq!(p.fixed_value("theme"), None);
        assert_eq!(p.fixed_value("density"), None);
        assert_eq!(p.fixed_value("auto_update"), Some("1"));
        let lang = |v: &str| build(|name| (name == "Language").then(|| v.to_string()), |_| None).fixed_value("language").map(str::to_string);
        assert_eq!(lang(" DE "), Some("de".into()), "a language in any case");
        assert_eq!(lang("fr"), None, "only one Daleris has");
    }
}
