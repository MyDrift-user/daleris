//! Daleris's own icon packs, Objects and Sheets. What gets which icon is in the tables in `assets/icons`: `types.txt` for
//! files, `languages.txt` for code, `tools.txt` for the settings files of tools and `folders.txt` for folders with a
//! well-known name. The pictures are drawn by
//! `assets/icons/draw`, which says how. The Phosphor pack is separate, in `phosphor_icons.rs`.

use std::collections::HashMap;
use std::sync::LazyLock;

use eframe::egui::{self, vec2, Align2, Color32, FontId, Rect};

use crate::fsx::DriveKind;
use crate::theme::file_icon_font;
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
}

/// How to draw an icon.
pub(super) enum Art {
    /// A picture of one of Daleris's own packs by its id, with text on it when there's room.
    Picture { id: &'static str, label: Option<String> },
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
const SMALL: u32 = 24;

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

fn by_file_name(name: &str) -> Option<&'static str> {
    TYPES.by_name.get(name).copied().or_else(|| TYPES.by_pattern.iter().find(|(pattern, _)| fits(name, pattern)).map(|(_, id)| *id))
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
        FOLDERS.get(t.name).copied().filter(|_| t.named_folders).unwrap_or("folder")
    } else if let Some(id) = by_file_name(t.name).or_else(|| TYPES.by_ending.get(t.ext).copied()) {
        id
    } else if t.ext.is_empty() {
        "blank"
    } else {
        return Art::Picture { id: "unknown", label: Some(t.ext.chars().take(4).collect::<String>().to_uppercase()) };
    };
    Art::Picture { id, label: None }
}

// ---------------------------------------------------------------- drawing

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

/// An SVG drawn at `side` pixels square, as premultiplied RGBA.
pub(super) fn render_svg(svg: &str, side: u32) -> Option<egui::ColorImage> {
    use resvg::{tiny_skia, usvg};
    let tree = usvg::Tree::from_str(svg, &usvg::Options::default()).ok()?;
    let mut pixmap = tiny_skia::Pixmap::new(side, side)?;
    let size = tree.size();
    let scale = side as f32 / size.width().max(size.height());
    let offset = |length: f32| (side as f32 - length * scale) / 2.0;
    let transform = tiny_skia::Transform::from_row(scale, 0.0, 0.0, scale, offset(size.width()), offset(size.height()));
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    Some(egui::ColorImage::from_rgba_premultiplied([side as usize, side as usize], pixmap.data()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn file(name: &str) -> IconFor<'_> {
        let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
        IconFor { kind: crate::util::kind_of(ext, false), ext, name, place: None, drive: None, is_root: false, is_system: false, cloud: None, dim: false, named_folders: true }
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
        ids.extend(["Home", "Desktop", "Downloads", "Documents", "Pictures", "Music", "Videos"].map(|p| by_place(p).expect(p))); // i18n-ignore: place names the code compares
        for kind in [DriveKind::Fixed, DriveKind::Removable, DriveKind::Network, DriveKind::Optical, DriveKind::Ram, DriveKind::Unknown] {
            ids.extend([by_drive(kind, false), by_drive(kind, true)]);
        }
        ids.extend(["OneDrive", "Dropbox", "GoogleDrive", "iCloud", "Nextcloud"].map(by_cloud)); // i18n-ignore: names of services
        for id in ids {
            assert!(picture("flat", id, 48).is_some() && picture(SHEETS_PACK, id, 16).is_some(), "{id}");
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
