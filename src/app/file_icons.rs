//! Daleris's own icon packs, Objects and Sheets. What gets which icon is in the tables in `assets/icons`: `types.txt` for
//! files, `languages.txt` for code, `tools.txt` for the settings files of tools and `folders.txt` for folders with a
//! well-known name. The pictures are drawn by
//! `assets/icons/draw`, which says how. The Phosphor pack is separate, in `phosphor_icons.rs`.

use std::collections::HashMap;
use std::sync::LazyLock;

use eframe::egui::{self, vec2, Align2, Color32, FontId, Rect};

use crate::fsx::DriveKind;
use crate::theme::file_icon_font;
pub(super) use crate::theme::render_svg;
use crate::util::Kind;

/// What's being drawn. `name` is the lowercase file name.
pub(super) struct IconFor<'a> {
    pub kind: Kind,
    pub ext: &'a str,
    pub name: &'a str,
    pub place: Option<&'a str>,
    pub drive: Option<DriveKind>,
    pub is_root: bool,
    pub is_system: bool,
    pub cloud: Option<&'a str>,
    pub dim: bool,
    /// folders with a well-known name get an icon of their own
    pub named_folders: bool,
    /// a badge for what a file is about, by the words in its name
    pub badge: bool,
}

/// How to draw an icon.
pub(super) enum Art {
    /// A picture of one of Daleris's own packs by its id, with text on it when there's room, and in its corner the badge
    /// of what the file is about.
    Picture { id: &'static str, label: Option<String>, badge: Option<&'static str> },
    /// A glyph from the Phosphor font.
    Glyph(&'static str, Color32),
    /// Phosphor's page in a colour, with the extension on it when there's room.
    Page { color: Color32, label: Option<String> },
}

// ---------------------------------------------------------------- the pictures

type Pictures = HashMap<&'static str, &'static str>;

fn read_pictures(text: &'static str) -> Pictures {
    text.lines().filter_map(|l| l.split_once('\t')).collect()
}

static OBJECTS: LazyLock<Pictures> = LazyLock::new(|| read_pictures(include_str!("../../assets/icons/objects.svgs")));
static SHEETS: LazyLock<Pictures> = LazyLock::new(|| read_pictures(include_str!("../../assets/icons/sheets.svgs")));

/// The settings file's name for the Sheets pack. Objects kept the name of the pack it replaced, "flat".
pub(super) const SHEETS_PACK: &str = "sheets";

/// Up to this size in pixels, icons that have a simpler drawing use it.
pub(super) const SMALL: u32 = 24;

/// The SVG of an icon for this size in pixels. Any pack but Sheets shows Objects, as it also stands in for icons of
/// other packs that aren't there.
pub(super) fn picture(pack: &str, id: &str, side: u32) -> Option<&'static str> {
    let pictures = if pack == SHEETS_PACK { &*SHEETS } else { &*OBJECTS };
    let small = if side <= SMALL { pictures.get(format!("{id}@small").as_str()) } else { None };
    small.or_else(|| pictures.get(id)).copied()
}

// ---------------------------------------------------------------- what gets what

#[derive(Default)]
struct Types {
    by_ending: HashMap<&'static str, &'static str>,
    by_name: HashMap<&'static str, &'static str>,
    /// names with stars in them, such as "readme.*" or "*.test.*"
    by_pattern: Vec<(&'static str, &'static str)>,
}

impl Types {
    fn add_names(&mut self, names: &'static str, id: &'static str) {
        for name in names.split_whitespace() {
            if name.contains('*') {
                self.by_pattern.push((name, id));
            } else {
                self.by_name.insert(name, id);
            }
        }
    }
}

/// Whether a name fits a pattern, where a star stands for anything, also nothing.
fn fits(name: &str, pattern: &str) -> bool {
    let Some((start, rest)) = pattern.split_once('*') else { return name == pattern };
    let Some(mut left) = name.strip_prefix(start) else { return false };
    let mut parts: Vec<&str> = rest.split('*').collect();
    let end = parts.pop().unwrap_or("");
    for part in parts {
        let Some(at) = left.find(part) else { return false };
        left = &left[at + part.len()..];
    }
    left.ends_with(end)
}

fn rows(text: &'static str) -> impl Iterator<Item = Vec<&'static str>> {
    text.lines().filter(|l| !l.is_empty() && !l.starts_with('#')).map(|l| l.split('|').map(str::trim).collect())
}

/// "c++" is "code-cpp": ids are plain letters.
fn letters_id(kind: &str, letters: &str) -> String {
    format!("{kind}-{}", letters.to_lowercase().replace('+', "p").replace('#', "sharp"))
}

static TYPES: LazyLock<Types> = LazyLock::new(|| {
    let mut t = Types::default();
    for row in rows(include_str!("../../assets/icons/types.txt")) {
        let [id, endings, names] = row[..] else { continue };
        t.by_ending.extend(endings.split_whitespace().map(|e| (e, id)));
        t.add_names(names, id);
    }
    for row in rows(include_str!("../../assets/icons/languages.txt")) {
        let [letters, _, endings] = row[..] else { continue };
        // the ids as the pictures have them, which live as long as the program
        let Some((id, _)) = OBJECTS.get_key_value(letters_id("code", letters).as_str()) else { continue };
        t.by_ending.extend(endings.split_whitespace().map(|e| (e, *id)));
    }
    for row in rows(include_str!("../../assets/icons/tools.txt")) {
        let [letters, _, names] = row[..] else { continue };
        let Some((id, _)) = OBJECTS.get_key_value(letters_id("tool", letters).as_str()) else { continue };
        t.add_names(names, id);
    }
    t
});

/// Folders with a well-known name, to the id of their icon.
static FOLDERS: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| {
    let mut folders = HashMap::new();
    for row in rows(include_str!("../../assets/icons/folders.txt")) {
        let [id, _, _, names] = row[..] else { continue };
        let Some((id, _)) = OBJECTS.get_key_value(format!("folder-{id}").as_str()) else { continue };
        folders.extend(names.split(',').map(|n| (n.trim(), *id)));
    }
    folders
});

/// What a file can be about: a folder's icon, to its badge and the icons that say the same without one.
static TOPICS: LazyLock<HashMap<&'static str, (&'static str, Vec<&'static str>)>> = LazyLock::new(|| {
    let mut topics = HashMap::new();
    for row in rows(include_str!("../../assets/icons/topics.txt")) {
        let [topic, same] = row[..] else { continue };
        let (Some((folder, _)), Some((badge, _))) = (OBJECTS.get_key_value(format!("folder-{topic}").as_str()), OBJECTS.get_key_value(format!("badge-{topic}").as_str())) else { continue };
        topics.insert(*folder, (*badge, same.split_whitespace().collect()));
    }
    topics
});

/// Words that say something as a whole name but too little, or something else, as a part of one.
const VAGUE: &[&str] = &[
    "file", "files", "datei", "dateien", "content", "contents", "data", "daten", "dati", "user", "account", "unit", "alt", "local", "system", "windows", "public", "best", "store", "app", "apps", "software",
    "print", "prints", "sport", "sports", "reise", "context", "state", "storage", "records", "sys", "root", "lib", "bin", "var", "etc", "integration", "native", "group", "groups", "house",
];

/// What `find` knows about one of the words in a name, the last word first, as it's the one that says what the thing is:
/// `my-app-cache` is a cache. Numbers are passed over, and a word can be the end of a longer one, as in `shopcache` or
/// `Stromrechnung`.
pub(super) fn by_word<T>(name: &str, find: impl Fn(&str) -> Option<T>) -> Option<T> {
    let known = |w: &str| if VAGUE.contains(&w) { None } else { find(w) };
    let mut words = name.split(|c: char| !c.is_alphabetic()).filter(|w| w.chars().count() >= 3).rev().peekable();
    let last = words.peek().copied()?;
    words.find_map(known).or_else(|| {
        // at least three letters before it, and five of its own: "contest" is no test and "berechnung" no invoice
        last.char_indices().skip(3).map(|(at, _)| &last[at..]).take_while(|end| end.chars().count() >= 5).find_map(known)
    })
}

/// The badge for a file with this name, unless its icon says it already.
fn topic_of(name: &str, icon: &str) -> Option<&'static str> {
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    let (badge, same) = by_word(stem, |w| TOPICS.get(FOLDERS.get(w)?))?;
    (!same.contains(&icon)).then_some(*badge)
}

fn by_file_name(name: &str) -> Option<&'static str> {
    TYPES.by_name.get(name).copied().or_else(|| TYPES.by_pattern.iter().find(|(pattern, _)| fits(name, pattern)).map(|(_, id)| *id))
}

/// How programs like to end the names of their own file types, and the ending whose icon says the same: a `.gamepack` is
/// a package, a `.shopbackup` a backup.
const TAILS: &[(&str, &str)] = &[
    ("pack", "pack"), ("package", "pack"), ("bundle", "pack"), ("pkg", "pack"), ("addon", "vsix"), ("plugin", "vsix"), ("extension", "vsix"),
    ("zip", "zip"), ("archive", "zip"), ("backup", "bak"), ("bak", "bak"), ("project", "csproj"), ("proj", "csproj"), ("prj", "csproj"), ("workspace", "sublime-workspace"),
    ("db", "db"), ("database", "db"), ("sqlite", "sqlite"), ("data", "dat"), ("cache", "cache"), ("temp", "tmp"), ("tmp", "tmp"), ("save", "sav"),
    ("config", "ini"), ("conf", "ini"), ("cfg", "ini"), ("settings", "ini"), ("prefs", "ini"), ("template", "template"), ("theme", "theme"), ("log", "log"), ("dump", "dmp"),
    ("json", "json"), ("xml", "xml"), ("yaml", "yaml"), ("yml", "yaml"), ("toml", "toml"), ("csv", "csv"), ("sql", "sql"), ("html", "html"), ("text", "txt"), ("txt", "txt"),
    ("script", "sh"), ("font", "ttf"), ("model", "obj"), ("audio", "mp3"), ("video", "mp4"), ("book", "epub"), ("playlist", "m3u"),
];

/// For an ending nobody knows: the ending of a kind of file it's likely to be, by how it ends. A number after it, as in
/// `.mypack2`, doesn't count.
pub(super) fn stand_in(ext: &str) -> Option<&'static str> {
    let word = ext.trim_end_matches(|c: char| c.is_ascii_digit());
    TAILS.iter().filter(|(tail, _)| word.ends_with(tail)).max_by_key(|(tail, _)| tail.len()).map(|(_, known)| *known)
}

fn by_place(place: &str) -> Option<&'static str> {
    Some(match place {
        "Home" => "place-home", // i18n-ignore: place name compared as a key
        "Desktop" => "place-desktop", // i18n-ignore: place name compared as a key
        "Downloads" => "place-downloads", // i18n-ignore: place name compared as a key
        "Documents" => "place-documents", // i18n-ignore: place name compared as a key
        "Pictures" => "place-pictures", // i18n-ignore: place name compared as a key
        "Music" => "place-music", // i18n-ignore: place name compared as a key
        "Videos" => "place-videos", // i18n-ignore: place name compared as a key
        "This PC" => "place-pc", // i18n-ignore: place name compared as a key
        _ => return None,
    })
}

fn by_drive(kind: DriveKind, is_system: bool) -> &'static str {
    match kind {
        DriveKind::Removable => "drive-usb",
        DriveKind::Network => "drive-network",
        DriveKind::Optical => "drive-optical",
        DriveKind::Ram => "drive-ram",
        // with Windows's panes on it
        DriveKind::Fixed | DriveKind::Unknown if is_system && cfg!(windows) => "drive-system",
        DriveKind::Fixed | DriveKind::Unknown => "drive",
    }
}

fn by_cloud(provider: &str) -> &'static str {
    let p = provider.to_lowercase();
    if p.contains("dropbox") {
        "cloud-dropbox"
    } else if p.contains("google") {
        "cloud-google"
    } else if p.contains("icloud") {
        "cloud-icloud"
    } else {
        "cloud-other"
    }
}

/// Whether a folder's name, in lower case, has an icon of its own.
pub(super) fn knows_folder(name: &str) -> bool {
    folder_by_name(name).is_some()
}

fn folder_by_name(name: &str) -> Option<&'static str> {
    FOLDERS.get(name).copied().or_else(|| by_word(name, |w| FOLDERS.get(w).copied()))
}

pub(super) fn resolve(t: &IconFor) -> Art {
    let id = if let Some(kind) = t.drive {
        by_drive(kind, t.is_system)
    } else if t.is_root {
        by_drive(DriveKind::Fixed, t.is_system)
    } else if let Some(place) = t.place.and_then(by_place) {
        place
    } else if let Some(provider) = t.cloud {
        by_cloud(provider)
    } else if t.kind == Kind::Folder {
        Some(t.name).filter(|_| t.named_folders).and_then(folder_by_name).unwrap_or("folder")
    } else if let Some(id) = by_file_name(t.name) {
        id
    } else {
        let known = TYPES.by_ending.get(t.ext).or_else(|| TYPES.by_ending.get(stand_in(t.ext)?)).copied();
        let id = known.unwrap_or(if t.ext.is_empty() { "blank" } else { "unknown" });
        let label = (id == "unknown").then(|| t.ext.chars().take(4).collect::<String>().to_uppercase());
        return Art::Picture { id, label, badge: topic_of(t.name, id).filter(|_| t.badge) };
    };
    Art::Picture { id, label: None, badge: None }
}

// ---------------------------------------------------------------- drawing

/// Puts a badge at the lower right corner of an icon, with a clear line around it so the two stay apart. It hangs out by
/// `out` pixels to the right and below, so it leaves the icon readable; the picture grows by as much on every side, which
/// keeps the icon in its middle.
pub(super) fn add_badge(icon: &egui::ColorImage, badge: &egui::ColorImage, out: [usize; 2]) -> egui::ColorImage {
    let ([iw, ih], [bw, bh]) = (icon.size, badge.size);
    let [w, h] = [iw + 2 * out[0], ih + 2 * out[1]];
    let mut both = egui::ColorImage::filled([w, h], Color32::TRANSPARENT);
    for y in 0..ih {
        let at = (y + out[1]) * w + out[0];
        both.pixels[at..at + iw].copy_from_slice(&icon.pixels[y * iw..(y + 1) * iw]);
    }
    let line = (iw / 20).max(1);
    let (left, top) = (w.saturating_sub(bw), h.saturating_sub(bh));
    for y in top.saturating_sub(line)..h {
        for x in left.saturating_sub(line)..w {
            let under = &mut both.pixels[y * w + x];
            // how much of the badge is within the line's width of here
            let near = (y.saturating_sub(line)..=y + line).flat_map(|v| (x.saturating_sub(line)..=x + line).map(move |u| (u, v)));
            let near = near.filter(|&(u, v)| u >= left && v >= top && u < left + bw && v < top + bh).map(|(u, v)| badge.pixels[(v - top) * bw + u - left].a()).max().unwrap_or(0);
            *under = under.gamma_multiply_u8(255 - near);
            if x >= left && y >= top {
                *under = under.blend(badge.pixels[(y - top) * bw + x - left]);
            }
        }
    }
    both
}

/// Text on an icon, once it's big enough to read.
pub(super) fn paint_label(p: &egui::Painter, r: Rect, label: &str, color: Color32, dim: bool) {
    if r.height() >= 28.0 {
        let size = r.height() * if label.chars().count() > 3 { 0.2 } else { 0.24 };
        let color = if dim { color.gamma_multiply(0.5) } else { color };
        p.text(r.center() + vec2(0.0, r.height() * 0.12), Align2::CENTER_CENTER, label, FontId::proportional(size), color);
    }
}

/// Glyph and page icons of the Phosphor pack need no picture.
pub(super) fn paint_font_art(p: &egui::Painter, r: Rect, art: &Art, dim: bool) {
    let shade = |c: Color32| if dim { c.gamma_multiply(0.5) } else { c };
    match art {
        Art::Glyph(glyph, color) => {
            p.text(r.center(), Align2::CENTER_CENTER, *glyph, file_icon_font(r.height()), shade(*color));
        }
        Art::Page { color, label } => {
            p.text(r.center(), Align2::CENTER_CENTER, egui_phosphor::fill::FILE, file_icon_font(r.height()), shade(*color));
            if let Some(label) = label {
                paint_label(p, r, label, Color32::WHITE, dim);
            }
        }
        Art::Picture { .. } => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn file(name: &str) -> IconFor<'_> {
        let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
        IconFor { kind: crate::util::kind_of(ext, false), ext, name, place: None, drive: None, is_root: false, is_system: false, cloud: None, dim: false, named_folders: true, badge: true }
    }

    fn folder(name: &str) -> IconFor<'_> {
        IconFor { kind: Kind::Folder, ..file(name) }
    }

    fn id_of(t: &IconFor) -> &'static str {
        match resolve(t) {
            Art::Picture { id, .. } => id,
            _ => panic!("{} isn't drawn by Daleris's own packs", t.name),
        }
    }

    #[test]
    fn every_picture_draws_in_both_packs() {
        assert!(OBJECTS.len() > 300, "{} pictures", OBJECTS.len());
        let ids = |p: &Pictures| p.keys().filter(|k| !k.ends_with("@small")).copied().collect::<HashSet<_>>();
        assert_eq!(ids(&OBJECTS), ids(&SHEETS), "the packs have the same icons");
        for (pack, pictures) in [("objects", &*OBJECTS), ("sheets", &*SHEETS)] {
            for (id, svg) in pictures {
                let img = render_svg(svg, 32).unwrap_or_else(|| panic!("{pack} {id}: the SVG doesn't parse"));
                assert!(img.pixels.iter().filter(|p| p.a() > 0).count() > 60, "{pack} {id}: draws next to nothing");
            }
        }
    }

    #[test]
    fn the_tables_only_name_pictures_there_are_and_nothing_twice() {
        let mut seen = HashSet::new();
        for row in rows(include_str!("../../assets/icons/types.txt")) {
            assert_eq!(row.len(), 3, "{row:?}");
            assert!(OBJECTS.contains_key(row[0]), "no picture for {}", row[0]);
            // "lock" is an ending and also a file's whole name
            for (e, kind) in row[1].split_whitespace().map(|e| (e, "ending")).chain(row[2].split_whitespace().map(|n| (n, "name"))) {
                assert!(seen.insert((e, kind)) && e == e.to_lowercase(), "{e} is there twice or not in lowercase");
            }
        }
        for (kind, table) in [("code", include_str!("../../assets/icons/languages.txt")), ("tool", include_str!("../../assets/icons/tools.txt"))] {
            for row in rows(table) {
                assert!(OBJECTS.contains_key(letters_id(kind, row[0]).as_str()), "no picture for {}", row[0]);
                for e in row[2].split_whitespace() {
                    assert!(seen.insert((e, if kind == "code" { "ending" } else { "name" })) && e == e.to_lowercase(), "{e} is there twice or not in lowercase");
                }
            }
        }
        let mut names = HashSet::new();
        for row in rows(include_str!("../../assets/icons/folders.txt")) {
            assert_eq!(row.len(), 4, "{row:?}");
            assert!(OBJECTS.contains_key(format!("folder-{}", row[0]).as_str()), "no picture for the folder {}", row[0]);
            for n in row[3].split(',').map(str::trim) {
                assert!(names.insert(n) && n == n.to_lowercase(), "{n} is there twice or not in lowercase");
            }
        }
    }

    #[test]
    fn files_get_their_icon_by_name_first_and_then_by_ending() {
        for (name, id) in [
            ("letter.docx", "word"), ("a.rs", "code-rs"), ("a.cpp", "code-cpp"), ("a.cs", "code-csharp"), ("a.zip", "zip"), ("a.7z", "7z"), ("package.json", "package"), ("other.json", "json"), ("readme.md", "readme"), ("notes.md", "markdown"),
            (".env.local", "key"), ("dockerfile", "docker"), ("arch.pkg.tar.zst", "linuxpackage"), ("a.zst", "zst"), ("license", "certificate"), ("cargo.lock", "lock"),
            ("agents.md", "agent"), ("claude.md", "agent-claude"), ("copilot-instructions.md", "agent-copilot"), ("vite.config.ts", "tool-vi"), ("tsconfig.build.json", "tool-ts"), ("login.test.tsx", "test"), ("index.d.ts", "typedef"), ("docker-compose.prod.yml", "docker"),
            ("security.md", "security"), ("security.ts", "code-ts"), ("history.js", "code-js"), ("robots.txt", "website"), ("desktop.ini", "systemfile"), ("ci.yml", "ci"), ("de.json", "translation"), (".env.example", "template"), ("app.sqlite-wal", "database"), ("noending", "blank"), ("a.qqqq", "unknown"),
            ("notes.textpack", "textpack"), ("mods.mrpack", "pack"), ("a.whateverpack", "pack"), ("a.mypack2", "pack"), ("a.shopbackup", "backup"), ("a.gameproj", "projectfile"), ("a.7", "unknown"), ("a.themepack", "theme"),
        ] {
            assert_eq!(id_of(&file(name)), id, "{name}");
        }
    }

    #[test]
    fn well_known_folders_have_their_own_icon_unless_switched_off() {
        for (name, id) in [
            ("appdata", "folder-appdata"), ("roaming", "folder-roaming"), ("local", "folder-local"), ("locallow", "folder-locallow"), (".git", "folder-git"), (".github", "folder-github"), ("node_modules", "folder-node_modules"),
            ("templates", "folder-templates"), ("vorlagen", "folder-templates"), ("games", "folder-games"), ("spiele", "folder-games"), (".claude", "folder-claude"), (".cursor", "folder-cursor"), ("skills", "folder-skills"), ("anything", "folder"),
        ] {
            assert_eq!(id_of(&folder(name)), id, "{name}");
            assert_eq!(id_of(&IconFor { named_folders: false, ..folder(name) }), "folder", "{name}, switched off");
        }
        let docs = IconFor { place: Some("Documents"), named_folders: false, ..folder("documents") }; // i18n-ignore: a place name the code compares
        assert_eq!(id_of(&docs), "place-documents", "the personal folders keep theirs");
    }

    #[test]
    fn places_drives_and_clouds_have_pictures() {
        let mut ids = vec!["folder", "blank", "unknown"];
        ids.extend(["Home", "Desktop", "Downloads", "Documents", "Pictures", "Music", "Videos", "This PC"].map(|p| by_place(p).expect(p))); // i18n-ignore: place names the code compares
        for kind in [DriveKind::Fixed, DriveKind::Removable, DriveKind::Network, DriveKind::Optical, DriveKind::Ram, DriveKind::Unknown] {
            ids.extend([by_drive(kind, false), by_drive(kind, true)]);
        }
        ids.extend(["OneDrive", "Dropbox", "GoogleDrive", "iCloud", "Nextcloud"].map(by_cloud)); // i18n-ignore: names of services
        for id in ids {
            assert!(picture("flat", id, 48).is_some() && picture(SHEETS_PACK, id, 16).is_some(), "{id}");
        }
    }

    #[test]
    fn words_in_a_name_say_what_its_about() {
        let badge = |name: &str| match resolve(&file(name)) {
            Art::Picture { badge, .. } => badge.unwrap_or(""),
            _ => "",
        };
        for (name, topic) in [
            ("log-2026-10-12.txt", "badge-logs"), ("server_log.csv", "badge-logs"), ("stromrechnung.pdf", "badge-invoices"), ("invoice 0042.docx", "badge-invoices"), ("db.backup.sql", "badge-backup"),
            ("2026-10-12.log", ""), ("log-1.log", ""), ("berechnung.xlsx", ""), ("contest.txt", ""), ("reisepass.pdf", ""), ("my file.txt", ""), ("archive-2.zip", ""), ("readme.md", ""), ("log", "badge-logs"),
        ] {
            assert_eq!(badge(name), topic, "{name}");
        }
        for (name, id) in [("whatevercache", "folder-temp"), ("whatever-cache", "folder-temp"), ("my-app-logs", "folder-logs"), ("photos from milan 2025", "folder-photos"), ("projektdokumente", "folder-docs"), ("transport", "folder"), ("local stuff", "folder"), ("q3 2026", "folder")] {
            assert_eq!(id_of(&folder(name)), id, "{name}");
        }
        let topics = rows(include_str!("../../assets/icons/topics.txt")).count();
        assert_eq!(TOPICS.len(), topics, "every topic is a folder with a badge");
        assert!(TOPICS.values().flat_map(|(_, same)| same).all(|id| OBJECTS.contains_key(id)));
    }

    #[test]
    fn a_badge_covers_only_its_corner() {
        let icon = egui::ColorImage::filled([18, 18], Color32::RED);
        let both = add_badge(&icon, &egui::ColorImage::filled([10, 10], Color32::BLUE), [6, 2]);
        assert_eq!(both.size, [30, 22]);
        let at = |x: usize, y: usize| both.pixels[y * 30 + x];
        assert_eq!((at(6, 2), at(29, 21), at(20, 12)), (Color32::RED, Color32::BLUE, Color32::BLUE));
        assert_eq!((at(19, 12), at(18, 12), at(0, 0)), (Color32::TRANSPARENT, Color32::RED, Color32::TRANSPARENT));
    }

    #[test]
    fn every_stand_in_is_a_type_both_packs_know() {
        for (tail, known) in TAILS {
            assert!(TYPES.by_ending.contains_key(known), "{tail}: {known}");
            assert!(crate::app::phosphor_icons::knows(known), "{tail}: Phosphor has nothing for {known}");
        }
    }

    #[test]
    fn a_star_stands_for_anything() {
        assert!(fits("readme.de.md", "readme.*") && fits("a.pkg.tar.zst", "*.pkg.tar.zst") && fits("a.b.test.ts", "*.test.*") && fits("webpack.prod.js", "webpack.*.js"));
        assert!(!fits("readme", "readme.*") && !fits("latest.ts", "*.test.*") && !fits("webpack.js", "webpack.*.js") && !fits("a.testing", "*.test.*"));
    }

    #[test]
    fn small_icons_use_the_simpler_drawing() {
        assert_ne!(picture("flat", "pdf", 24), picture("flat", "pdf", 25));
        assert_ne!(picture("flat", "pdf", 48), picture(SHEETS_PACK, "pdf", 48));
        assert_eq!(picture("flat", "calendar", 16), picture("flat", "calendar", 48), "one that has none uses the other");
    }
}
