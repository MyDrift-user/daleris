//! "Compress to" in the menu: the usual formats at once, and a dialog for the others, how strongly, and a password.

use super::*;
use super::menu::{MEntry, G_ORG};
use super::ops::file_name;
use crate::archive::{self, Packing};
use crate::fileops::{free_name, Kind as Job};

/// What the dialog calls a format, and the ending that stands for it.
const FORMATS: [(&str, &str); 7] = [("ZIP", ".zip"), ("7z", ".7z"), ("TAR", ".tar"), ("TAR.GZ", ".tar.gz"), ("TAR.XZ", ".tar.xz"), ("TAR.ZST", ".tar.zst"), ("TAR.BZ2", ".tar.bz2")];

const STRENGTHS: [&str; 3] = [tx("Fast"), tx("Normal"), tx("Strong")];

/// The longest password 7-Zip takes for a ZIP.
const LONGEST: usize = 99;

/// The dialog.
pub(super) struct Compressing {
    paths: Vec<PathBuf>,
    folder: PathBuf,
    /// without the ending
    name: String,
    format: usize,
    packing: Packing,
    word: String,
    shown: bool,
    focus: bool,
    /// whether there's something at this place already, None until that's known
    looked: Option<(PathBuf, Option<bool>)>,
}

/// The folder an archive of these goes to, and its name: that of the one, or of the folder they're in.
fn place_for(paths: &[PathBuf], is_dir: bool) -> Option<(PathBuf, String)> {
    let dir = paths.first()?.parent()?.to_path_buf();
    let name = match paths {
        [one] if is_dir => file_name(one),
        [one] => one.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
        _ => dir.file_name().map_or_else(|| tr("Archive").to_string(), |n| n.to_string_lossy().into_owned()),
    };
    Some((dir, name))
}

/// The file's whole name, also for someone who types the ending. None for one that can't be.
fn whole_name(name: &str, ending: &str) -> Option<String> {
    let name = name.trim();
    let bare = name.len().checked_sub(ending.len()).filter(|at| name.is_char_boundary(*at) && name[*at..].eq_ignore_ascii_case(ending)).map_or(name, |at| &name[..at]);
    let whole = format!("{bare}{ending}");
    let bad = bare.is_empty() || whole.contains(['/', '\0']) || whole.len() > 220 || (cfg!(windows) && archive::for_windows(&whole) != whole);
    (!bad).then_some(whole)
}

pub(super) fn menu_entry(paths: &[PathBuf]) -> MEntry {
    let at_once = |key: &str, label: &str, ending| MEntry::act(key, I_ZIP, label, "", 0, Act::Pack(paths.to_vec(), ending));
    let kids = vec![
        at_once("zip:zip", tr("ZIP File"), ".zip"),
        at_once("zip:7z", tr("7z File"), ".7z"),
        at_once("zip:tar", tr("TAR File"), ".tar"),
        MEntry::act("zip:more", I_SETTINGS, tr("More options…"), "", 1, Act::PackAs(paths.to_vec())),
    ];
    // the key is from when it was one entry for ZIP: whoever hid or moved that finds this one so
    MEntry::sub("app:zip", I_ZIP, tr("Compress to"), G_ORG, kids)
}

fn edit(text: &mut String, width: f32) -> egui::TextEdit<'_> {
    egui::TextEdit::singleline(text).desired_width(width).min_size(vec2(0.0, 30.0)).align(Align2::LEFT_CENTER)
}

impl App {
    /// Packs the items beside them.
    pub(super) fn pack(&mut self, paths: Vec<PathBuf>, ending: &'static str) {
        let Some(first) = paths.first().cloned() else { return };
        self.away(&first.clone(), "pack", move || place_for(&paths, first.is_dir()).map(|(dir, name)| (free_name(&dir, format!("{name}{ending}").as_ref()), paths)), |app, found| {
            if let Some((to, paths)) = found {
                app.start_job(Job::Pack, paths, Some(to));
            }
        });
    }

    pub(super) fn ask_pack(&mut self, paths: Vec<PathBuf>) {
        let Some(first) = paths.first().cloned() else { return };
        self.away(&first.clone(), "pack", move || place_for(&paths, first.is_dir()).map(|place| (place, paths)), |app, found| {
            if let Some(((folder, name), paths)) = found {
                app.compressing = Some(Compressing { paths, folder, name, format: 0, packing: Packing::default(), word: String::new(), shown: false, focus: true, looked: None });
            }
        });
    }

    /// Selects a new archive in the folders that still have just what was packed selected. Whoever chose something else
    /// meanwhile keeps that: the next key would be for the wrong file.
    pub(super) fn show_packed(&mut self, to: &Path, from: &[PathBuf]) {
        let (Some(dir), name) = (to.parent(), file_name(to)) else { return };
        let packed: HashSet<String> = from.iter().filter_map(|p| p.file_name()).map(|n| key_of(n).into_owned()).collect();
        let ids: Vec<u64> = self.tabs.iter().filter(|t| !t.searching() && t.rename.is_none() && t.sel == packed && t.dir().is_some_and(|d| fsx::same_path(d, dir))).map(|t| t.id).collect();
        for id in ids {
            self.with_tab(id, |app, t| {
                t.select_after_load = Some(name.clone());
                app.start_load(t, true);
            });
        }
    }

    pub(super) fn compress_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.compressing.take() else { return };
        let ending = FORMATS[d.format].1;
        let to = whole_name(&d.name, ending).map(|n| d.folder.join(n));
        if let Some(to) = to.as_ref().filter(|to| d.looked.as_ref().is_none_or(|(p, _)| p != *to)) {
            d.looked = Some((to.clone(), None));
            let at = to.clone();
            self.away(to, "pack-target", move || (at.symlink_metadata().is_ok(), at), |app, (there, at)| {
                if let Some((_, l)) = app.compressing.as_mut().and_then(|c| c.looked.as_mut()).filter(|(p, _)| *p == at) {
                    *l = Some(there);
                }
            });
        }
        let there = d.looked.as_ref().filter(|(p, _)| Some(p) == to.as_ref()).and_then(|l| l.1);
        let (locks, packs) = (matches!(ending, ".zip" | ".7z"), ending != ".tar");
        let (mut go, mut cancel, mut pick) = (false, false, false);
        let modal = egui::Modal::new(egui::Id::unique("compress")).frame(ops::dialog_frame(ctx)).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 100.0).clamp(360.0, 520.0));
            ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0_f32, LINE());
            let title = match d.paths.as_slice() {
                [one] => trf!("Compress \"{name}\"", name = file_name(one)),
                more => trf!("Compress {n} items", n = fmt_count(more.len())),
            };
            ui.add(egui::Label::new(egui::RichText::new(title).size(16.0).strong()).truncate());
            ui.add_space(12.0);
            let label_w = [tr("Name"), tr("Folder"), tr("Format"), tr("Compression"), tr("Password")].iter().map(|l| text_w(ui, l, 13.5)).fold(0.0, f32::max) + 16.0;
            let line = |ui: &mut Ui, label: &str, tip: &str, control: &mut dyn FnMut(&mut Ui)| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let (r, resp) = ui.allocate_exact_size(vec2(label_w - 8.0, by_look(30.0, 32.0)), Sense::hover());
                    ui.painter().text(r.left_center(), Align2::LEFT_CENTER, label, FontId::proportional(13.5), TEXT());
                    if !tip.is_empty() {
                        resp.on_hover_text(tip);
                    }
                    control(ui);
                });
                ui.add_space(4.0);
            };
            line(ui, tr("Name"), "", &mut |ui| {
                let why = if to.is_none() && !d.name.trim().is_empty() { Some(tr("A file can't have this name")) } else { (there == Some(true)).then_some(tr("There's something with this name in the folder already")) };
                // room for the longest ending, so that nothing moves with another format
                let room = FORMATS.iter().map(|f| text_w(ui, f.1, 13.5)).fold(0.0, f32::max);
                let mut field = edit(&mut d.name, ui.available_width() - room - 8.0);
                if why.is_some() {
                    field = field.text_color(WARN());
                }
                let mut r = ui.add(field);
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, tr("Name")));
                if let Some(why) = why {
                    r = r.on_hover_text(why);
                }
                if std::mem::take(&mut d.focus) {
                    r.request_focus();
                }
                let (e, _) = ui.allocate_exact_size(vec2(room, by_look(30.0, 32.0)), Sense::hover());
                ui.painter().text(e.left_center(), Align2::LEFT_CENTER, ending, FontId::proportional(13.5), DIM());
            });
            line(ui, tr("Folder"), "", &mut |ui| {
                let name = truncated(ui, &file_name(&d.folder), FontId::proportional(13.5), TEXT(), ui.available_width() - 60.0);
                let name = name.rows.first().map(|r| r.text()).unwrap_or_default();
                pick = settings_page::button(ui, Some(I_FOLDER), &name, true).on_hover_text(d.folder.display().to_string()).clicked();
            });
            line(ui, tr("Format"), "", &mut |ui| {
                let all: Vec<(String, bool)> = FORMATS.iter().map(|f| (f.0.to_string(), true)).collect();
                if let Some(i) = field_dropdown(ui, "pack-format", 160.0, FORMATS[d.format].0, &all, Some(d.format), true).1 {
                    d.format = i;
                }
            });
            line(ui, tr("Compression"), if packs { tr("Strong takes longer and makes the file smaller") } else { tr("A TAR only puts files together, it doesn't make them smaller") }, &mut |ui| {
                let all: Vec<(String, bool)> = STRENGTHS.iter().map(|s| (tr(s).to_string(), true)).collect();
                let now = if packs { tr(STRENGTHS[d.packing.strength]) } else { tr("Not compressed") };
                if let Some(i) = field_dropdown(ui, "pack-strength", 160.0, now, &all, Some(d.packing.strength), packs).1 {
                    d.packing.strength = i;
                }
            });
            let odd = ending == ".zip" && !d.word.is_ascii();
            let about = match ending {
                _ if odd => tr(crate::fileops::ODD_PASSWORD),
                _ if !locks => tr("Only ZIP and 7z can have a password"),
                ".7z" => tr("Nobody can open the archive without it, or see the names in it. If you lose it, there's no way to get it back"),
                _ => tr("Nobody can open what's in the archive without it, only see the names. If you lose it, there's no way to get it back"),
            };
            line(ui, tr("Password"), about, &mut |ui| {
                // one that was typed is kept for when the format changes back
                let mut nothing = String::new();
                let text = if locks { &mut d.word } else { &mut nothing };
                let mut field = edit(text, ui.available_width() - 40.0).password(!d.shown).char_limit(LONGEST);
                if odd {
                    field = field.text_color(WARN());
                }
                let r = ui.add_enabled(locks, field);
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, locks, tr("Password")));
                r.on_hover_text(about).on_disabled_hover_text(about);
                if icon_button(ui, if d.shown { I_HIDE } else { I_EYE }, if d.shown { tr("Hide the password") } else { tr("Show the password") }, locks).clicked() {
                    d.shown = !d.shown;
                }
            });
            ui.add_space(10.0);
            // what's typed in this frame is looked at too: Enter can come right behind it
            let odd = ending == ".zip" && !d.word.is_ascii();
            let ready = to.is_some() && there == Some(false) && !odd;
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                cancel = ui.add(secondary_button(tr("Cancel"))).clicked();
                let mut button = ui.add_enabled(ready, primary_button(tr("Compress"), ready));
                if odd {
                    button = button.on_disabled_hover_text(tr(crate::fileops::ODD_PASSWORD));
                }
                go = button.clicked() || (ready && ops::enter_says_yes(ui));
            });
        });
        // what was chosen in this very frame counts from the next one on
        if go && FORMATS[d.format].1 == ending {
            d.packing.password = (locks && !d.word.is_empty()).then_some(d.word);
            self.start_job_as(Job::Pack, d.paths, to, false, d.packing);
            return;
        }
        if cancel || modal.should_close() {
            return;
        }
        self.compressing = Some(d);
        if pick {
            self.pick_folder(|app, p| {
                if let Some(c) = &mut app.compressing {
                    c.folder = p;
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_archive_is_named_after_what_goes_in() {
        let p = |n: &str| Path::new("top").join("in").join(n);
        let name = |paths: &[PathBuf], is_dir| place_for(paths, is_dir).unwrap().1;
        assert_eq!((name(&[p("a.b.txt")], false), name(&[p("v1.2")], true), name(&[p("a"), p("b")], false)), ("a.b".into(), "v1.2".into(), "in".into()));
        assert_eq!(whole_name(" photos.TAR.gz ", ".tar.gz").as_deref(), Some("photos.tar.gz"));
        assert_eq!(whole_name("photos.zip", ".7z").as_deref(), Some("photos.zip.7z"));
        assert_eq!((whole_name("ü", ".zip").as_deref(), whole_name(".zip", ".zip"), whole_name("a/b", ".zip"), whole_name(" ", ".zip")), (Some("ü.zip"), None, None, None));
    }
}
