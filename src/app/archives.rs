//! Archives in the window: they open like folders, files in them open as copies, and the menu takes them apart. New ones
//! are packed by `compress`.

use super::*;
use super::menu::{MEntry, G_ORG};
use crate::archive::{self, Problem};
use crate::fileops::{free_name, Kind as Job};

/// A password that's asked for, and what goes on with it.
pub(super) struct PasswordAsked {
    file: PathBuf,
    text: String,
    wrong: bool,
    focus: bool,
    then: Box<dyn FnOnce(&mut App) + Send>,
}

/// Is this folder in an archive, or one itself?
pub(super) fn in_archive(t: &Tab) -> bool {
    t.dir().is_some_and(|d| archive::of(d).is_some())
}

impl App {
    /// Opens a file: an archive like a folder, a file in one as a copy, anything else with its program.
    pub(super) fn open_file(&mut self, t: &mut Tab, p: PathBuf) {
        let is_archive = self.settings.open_archives && p.file_name().is_some_and(|n| archive::is_name(&n.to_string_lossy())) && !fsx::is_shell(&p);
        let id = t.id;
        let go = move |app: &mut App, p: PathBuf| {
            if is_archive {
                app.with_tab(id, |app, t| app.navigate(t, Loc::Dir(p)));
            } else {
                shell::open(&p);
            }
        };
        if fsx::is_remote(&p) {
            self.with_file_from(p, go);
        } else if archive::is_inside(&p) {
            self.with_copy_of(p, go);
        } else if is_archive {
            self.navigate(t, Loc::Dir(p));
        } else {
            shell::open(&p);
        }
    }

    /// Gives `then` a file in an archive as one on the disk, after asking for the password if there is one.
    pub(super) fn with_copy_of(&mut self, p: PathBuf, then: impl FnOnce(&mut App, PathBuf) + Send + 'static) {
        let q = p.clone();
        self.away(&p.clone(), "from-archive", move || archive::to_temp(&q).map(|copy| (copy, archive::is_damaged(&q))), move |app, copy| match copy {
            Ok((copy, damaged)) => {
                then(app, copy);
                if damaged {
                    app.toast(tr(archive::DAMAGED), true);
                }
            }
            Err(Problem::Password { wrong }) => {
                let Some((file, _)) = archive::of(&p) else { return };
                app.ask_password(file, wrong, move |app| app.with_copy_of(p, then));
            }
            Err(e) => app.toast(trf!("Couldn't open {name}: {error}", name = ops::file_name(&p), error = e.say()), true),
        });
    }

    /// Acts that would change what's in an archive, or need a real folder. True when `a` is one, which is then left be.
    pub(super) fn not_in_archives(&mut self, a: &Act, t: &Tab) -> bool {
        let here = match a {
            Act::Cut | Act::Paste | Act::StartRename | Act::Delete(_) | Act::NewFolder | Act::NewTextFile | Act::NewFrom(_) | Act::NewLikeWindows(_) | Act::Import(_) | Act::KeepLocal(_) | Act::NativeMenu(_) | Act::Terminal => in_archive(t) && !t.searching() || t.searching() && in_archive(t),
            Act::PasteInto(d) | Act::TerminalAt(d) => archive::of(d).is_some(),
            _ => false,
        };
        if here {
            self.toast(tr("An archive can only be looked into. Extract it to change what's in it"), true);
        }
        here
    }

    /// `extract` for an archive: into a new folder beside it, or one the person chooses.
    pub(super) fn extract_archive(&mut self, file: PathBuf, to: Option<PathBuf>) {
        let into = to.or_else(|| Some(file.parent()?.to_path_buf()));
        let Some(into) = into else { return };
        let look = {
            let file = file.clone();
            move || {
                let names = archive::open(&file)?.top();
                let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
                Ok((names.into_iter().map(|n| file.join(n)).collect::<Vec<_>>(), free_name(&into, archive::stem(&name).as_ref())))
            }
        };
        let again = file.clone();
        self.away(&file.clone(), "extract", look, move |app, found: Result<_, Problem>| match found {
            Ok((names, _)) if names.is_empty() => app.toast(tr("There's nothing in this archive"), true),
            Ok((names, folder)) => {
                app.start_job(Job::Copy, names, Some(folder));
            }
            Err(Problem::Password { wrong }) => app.ask_password(again.clone(), wrong, move |app| app.acts.push(Act::Extract(again))),
            Err(e) => app.toast(trf!("Couldn't open {name}: {error}", name = ops::file_name(&again), error = e.say()), true),
        });
    }

    pub(super) fn ask_password(&mut self, file: PathBuf, wrong: bool, then: impl FnOnce(&mut App) + Send + 'static) {
        self.password_asked = Some(PasswordAsked { file, text: String::new(), wrong, focus: true, then: Box::new(then) });
    }

    pub(super) fn password_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.password_asked.take() else { return };
        let (mut go, mut cancel) = (false, false);
        let modal = egui::Modal::new(egui::Id::unique("archive_password")).frame(ops::dialog_frame(ctx)).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.label(egui::RichText::new(trf!("Password for {name}", name = ops::file_name(&d.file))).size(16.0).strong());
            ui.add_space(12.0);
            let r = password_field(ui, &mut d.text, d.wrong, ui.available_width());
            if std::mem::take(&mut d.focus) {
                r.request_focus();
            }
            ui.add_space(14.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let ready = !d.text.is_empty();
                cancel = ui.add(secondary_button(tr("Cancel"))).clicked();
                go = ui.add_enabled(ready, primary_button(tr("Open"), ready)).clicked() || (ready && ui.input(|i| i.key_pressed(Key::Enter)));
            });
        });
        if go {
            archive::set_password(&d.file, &d.text);
            // what couldn't be shown without it can be now
            self.preview.path = None;
            (d.then)(self);
        } else if !cancel && !modal.should_close() {
            self.password_asked = Some(d);
        }
    }

    /// What the menu has for archives, and for packing.
    pub(super) fn archive_entries(&self, paths: &[PathBuf], row: &Row) -> Vec<MEntry> {
        let mut v = Vec::new();
        // on a server nothing is packed or taken apart
        if fsx::is_remote(&row.path) {
            return v;
        }
        if archive::is_inside(&row.path) {
            v.push(MEntry::act("app:extractto", I_FOLDER, tr("Extract to…"), "", G_ORG, Act::ExtractTo(paths.to_vec())));
            return v;
        }
        if paths.len() == 1 && !row.is_dir && archive::is_name(&row.name) && !fsx::is_shell(&row.path) {
            v.push(MEntry::act("app:extract", I_NEWFOLDER, trf!("Extract to \"{folder}\"", folder = archive::stem(&row.name)), "", G_ORG, Act::Extract(row.path.clone())));
            v.push(MEntry::act("app:extractto", I_FOLDER, tr("Extract to…"), "", G_ORG, Act::ExtractTo(paths.to_vec())));
        } else if row.path.parent().is_some() && !fsx::is_shell(&row.path) {
            v.push(compress::menu_entry(paths));
        }
        v
    }
}

/// Dots, and the red of a wrong one with why in its tooltip.
pub(super) fn password_field(ui: &mut Ui, text: &mut String, wrong: bool, width: f32) -> Response {
    let r = ui.add(egui::TextEdit::singleline(text).password(true).desired_width(width - 8.0).min_size(vec2(0.0, 30.0)).align(egui::Align2::LEFT_CENTER));
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, tr("Password")));
    if wrong {
        ui.painter().rect_stroke(r.rect, CornerRadius::same(4), Stroke::new(1.0_f32, WARN()), StrokeKind::Inside);
        return r.on_hover_text(tr("That isn't the archive's password"));
    }
    r
}
