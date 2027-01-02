//! Settings > Git: what Daleris shows of it, the servers it knows, and the person's own git settings, which are git's.

use super::settings_page::{button, group, managed_note, row, section, switch_row, switch_row_if, Forced, SUB};
use super::*;
use crate::git::{self, Kind};

#[derive(Default)]
pub(super) struct PageState {
    /// when git was last looked for, or its settings read
    asked: Option<Instant>,
    /// name, email and first branch: as git has them, and as they're being typed
    own: Option<([String; 3], [String; 3])>,
    /// those are on the screen, set in each frame that draws them
    own_shown: bool,
    new_server: String,
}

impl App {
    pub(super) fn page_git(&mut self, ui: &mut Ui) {
        let Some(program) = git::here().flatten() else {
            // it may be installed while the page is open
            if self.git.page.asked.is_none_or(|t| t.elapsed() > Duration::from_secs(3)) {
                self.git.page.asked = Some(Instant::now());
                self.aside("git", git::look_for_it, |_, ()| {});
            }
            if git::here().is_some() {
                ui.horizontal(|ui| {
                    ui.label(tr("Git isn't installed. It's free, from"));
                    if ui.add(egui::Link::new(egui::RichText::new("git-scm.com").color(ACCENT()))).clicked() {
                        shell::open_url("https://git-scm.com");
                    }
                });
                ui.ctx().request_repaint_after(Duration::from_secs(3));
            }
            return;
        };
        let (mut ch, mut again) = (false, false);
        group(ui, |ui| {
            let s = &mut self.settings;
            ch |= switch_row(ui, 0.0, &mut s.git, "git", tr("Show Git in folders"), tr("In the folders of a repository: marks on what has changed, the branch, and links to its page on the web."), None);
            let on = s.git;
            let off = || Forced::off(!on, &[(tr("Show Git in folders"), tr("Off"))]);
            ch |= switch_row_if(ui, SUB, off(), &mut s.git_marks, "git_marks", tr("Marks on files"), tr("Changed, new, staged, renamed or in conflict. Ignored files are faint. Point at a file's icon for what its mark says."), None);
            if switch_row_if(ui, SUB, off(), &mut s.git_hide_ignored, "git_hide_ignored", tr("Hide ignored files"), tr("What a repository's .gitignore leaves out. It's in the filter panel too."), None) {
                (ch, again) = (true, true);
            }
            if switch_row_if(ui, SUB, off(), &mut s.git_network, "git_network", tr("On network drives too"), tr("Git looks at every file of the repository, which takes long over a network and loads the server."), None) {
                ch = true;
                self.git_forget();
            }
            let on = self.settings.git;
            ch |= switch_row_if(ui, SUB, Forced::off(!on, &[(tr("Show Git in folders"), tr("Off"))]), &mut self.settings.git_fetch, "git_fetch", tr("Fetch by itself"), tr("Asks the server every ten minutes what's new, for the repository you're looking at. Your files stay as they are. It never asks you to sign in for that."), None);
            ch |= switch_row_if(ui, SUB, Forced::off(!on, &[(tr("Show Git in folders"), tr("Off"))]), &mut self.settings.git_stay, "git_stay", tr("Changes stay with their branch"), tr("When you switch here, what's changed goes into a stash of the branch you leave, and comes back when you switch back to it. It stays in the stash where it would be in conflict or other changes are in the folder. A new branch takes the changes along."), None);
        });
        if again {
            self.refilter_tabs();
        }
        ui.add_space(22.0);
        section(ui, tr("Columns in the Details view"), tr("In the folders of a repository. Right-clicking the column titles switches them too."), |ui| {
            let on = self.settings.git;
            for (key, label, value) in self.settings.git_columns() {
                let off = Forced::off(!on, &[(tr("Show Git in folders"), tr("Off"))]);
                ch |= switch_row_if(ui, 0.0, off, value, key, tr(label), "", None);
            }
        });
        section(ui, tr("Projects"), "", |ui| {
            let fixed = policy::is_fixed("git_projects");
            let own = !self.settings.git_projects.is_empty();
            let folder = self.projects_folder().display().to_string();
            let (mut pick, mut usual) = (false, false);
            let tip = format!("{}\n\n{folder}", tr("Where repositories go that you get from a server. It's made when it's first used."));
            row(ui, 0.0, tr("Folder for projects"), Some(egui::RichText::new(&folder).monospace().size(12.0).color(DIM())), &tip, |ui| {
                let b = button(ui, Some(I_FOLDER), tr("Choose folder…"), !fixed);
                pick = b.clicked();
                usual = icon_button(ui, I_UNDO, tr("Back to Projects in your Home folder"), own && !fixed).clicked();
                if fixed {
                    managed_note(ui);
                }
                b
            });
            if pick {
                self.pick_projects_folder();
            } else if usual {
                self.settings.git_projects.clear();
                ch = true;
            }
            ch |= switch_row(ui, 0.0, &mut self.settings.git_sorted, "git_sorted", tr("Sorted by server and owner"), tr("A clone goes into a folder for its server and one for its owner in there, as in github.com, owner, name. What's there already stays where it is."), None);
            ch |= switch_row(ui, 0.0, &mut self.settings.git_open, "git_open", tr("Open after cloning"), tr("A repository that was just cloned opens in a new tab."), None);
        });
        ch |= self.git_servers_card(ui);
        self.git_own_card(ui, program);
        if ch {
            self.save_settings();
        }
    }

    pub(super) fn pick_projects_folder(&self) {
        self.pick_folder(|app, p| {
            app.settings.git_projects = p.to_string_lossy().into_owned();
            app.save_settings();
        });
    }

    /// Which kind each server is, as a link to a file looks different on each.
    fn git_servers_card(&mut self, ui: &mut Ui) -> bool {
        let fixed = policy::is_fixed("git_servers");
        let mut ch = false;
        section(ui, tr("Servers"), tr("Those of the repositories you've opened. What runs on one decides how a link to a file there looks. Daleris doesn't ask the server."), |ui| {
            let kinds = ["GitHub", "GitLab", tr("Forgejo or Gitea"), tr("Something else")];
            let items: Vec<(String, bool)> = kinds.iter().map(|k| (k.to_string(), true)).collect();
            let mut remove = None;
            // always there, and what runs on them is no question
            for host in git_sync::WELL_KNOWN {
                let kind = git::Kind::of(host);
                row(ui, 0.0, host, None, "", |ui| ui.label(egui::RichText::new(if kind == git::Kind::Forgejo { tr("Forgejo or Gitea") } else { kind.name().unwrap_or_default() }).color(DIM())));
            }
            for i in 0..self.settings.git_servers.len() {
                let host = self.settings.git_servers[i].0.clone();
                if git_sync::WELL_KNOWN.contains(&host.as_str()) {
                    continue;
                }
                let at = Kind::ALL.iter().position(|(k, _)| *k == self.settings.git_kind(&host)).unwrap_or(3);
                let tip = if at == 3 { tr("Links open the repository's page, not the file's.") } else { "" };
                row(ui, 0.0, &host, None, tip, |ui| {
                    if icon_button(ui, I_CLOSE, tr("Remove"), !fixed).clicked() {
                        remove = Some(i);
                    }
                    let (resp, picked) = field_dropdown(ui, ("git-server", &host), 180.0, kinds[at], &items, Some(at), !fixed);
                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, !fixed, &host));
                    if let Some(p) = picked {
                        self.settings.git_servers[i].1 = Some(Kind::ALL[p].0);
                        ch = true;
                    }
                    if fixed {
                        managed_note(ui);
                    }
                    resp
                });
            }
            if let Some(i) = remove {
                self.settings.git_servers.remove(i);
                ch = true;
            }
            let mut add = false;
            let text = &mut self.git.page.new_server;
            let host = text.trim().to_lowercase();
            let good = !fixed && !host.is_empty() && host.chars().all(|c| c.is_alphanumeric() || ".-_:[]".contains(c)) && !git_sync::WELL_KNOWN.contains(&host.as_str()) && !self.settings.git_servers.iter().any(|(h, _)| *h == host);
            let example = "git.example.org";
            row(ui, 0.0, tr("Add a server"), None, &trf!("For example: {example}", example = example), |ui| {
                add = icon_button(ui, I_ADD, tr("Add"), good).clicked();
                let field = ui.add_enabled(!fixed, egui::TextEdit::singleline(text).desired_width(200.0).min_size(vec2(0.0, 30.0)).align(Align2::LEFT_CENTER));
                field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, !fixed, tr("Add a server")));
                add |= good && field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                field
            });
            if add {
                text.clear();
                self.settings.git_servers.push((host, None));
                ch = true;
            }
        });
        ch
    }

    /// Who the person is in their commits. These are git's own settings, for every program that uses it.
    fn git_own_card(&mut self, ui: &mut Ui, program: git::Git) {
        self.git.page.own_shown = true;
        // now and then again, as they can be set in a terminal too, but not while something is typed
        let typing = self.git.page.own.as_ref().is_some_and(|(is, typed)| is != typed) || ui.ctx().egui_wants_keyboard_input();
        if !typing && self.git.page.asked.is_none_or(|t| t.elapsed() > Duration::from_secs(5)) {
            self.git.page.asked = Some(Instant::now());
            self.aside("git-own", move || program.own(), App::git_own_read);
        }
        let mut done = false;
        section(ui, tr("Your Git settings"), tr("Git's own, for all your repositories and every program that uses Git."), |ui| {
            let mut none = Default::default();
            let own = self.git.page.own.as_mut();
            let here = own.is_some();
            let (is, typed) = own.unwrap_or(&mut none);
            for (i, (label, tip)) in [
                (tr("Name"), tr("Stands in every commit you make.")),
                (tr("Email"), tr("Stands in every commit you make, for everyone to see. Servers find your account by it.")),
                (tr("First branch"), tr("What the branch of a new repository is called.")),
            ]
            .into_iter()
            .enumerate()
            {
                row(ui, 0.0, label, None, tip, |ui| {
                    let width = 280.0_f32.min(ui.available_width() * 0.6);
                    let r = ui.add_enabled(here, egui::TextEdit::singleline(&mut typed[i]).desired_width(width).min_size(vec2(0.0, 30.0)).align(Align2::LEFT_CENTER));
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, here, label));
                    if r.lost_focus() {
                        done = true;
                        if ui.input(|i| i.key_pressed(Key::Escape)) {
                            typed[i].clone_from(&is[i]);
                        }
                    }
                    r
                });
            }
        });
        if done {
            self.git_own_done(false);
        }
    }

    fn git_own_read(app: &mut App, own: [String; 3]) {
        // what's being typed meanwhile stays
        let typed = match app.git.page.own.take() {
            Some((is, typed)) => std::array::from_fn(|i| if typed[i] == is[i] { own[i].clone() } else { typed[i].clone() }),
            None => own.clone(),
        };
        app.git.page.own = Some((own, typed));
    }

    /// Once a frame: a field that's gone because another page or tab came is done too, though it never said so.
    pub(super) fn git_own_tend(&mut self) {
        if !std::mem::take(&mut self.git.page.own_shown) {
            self.git_own_done(false);
        }
    }

    /// Hands git what was typed. `wait`: at the end of the program.
    pub(super) fn git_own_done(&mut self, wait: bool) {
        let Some((is, typed)) = &mut self.git.page.own else { return };
        let set = own_changes(is, typed);
        if set.is_empty() {
            return;
        }
        let Some(program) = git::here().flatten() else { return };
        let job = move || (set.into_iter().filter_map(|(key, value)| program.set_own(key, &value).err()).last(), program.own());
        if wait {
            job();
            return;
        }
        self.aside("git-own", job, |app, (failed, own)| {
            App::git_own_read(app, own);
            if let Some(e) = failed {
                app.toast(trf!("Git didn't take it: {error}", error = e), true);
            }
        });
    }
}

/// What was typed into the fields for git's own settings and isn't git's yet. From now on it counts as that.
fn own_changes(is: &mut [String; 3], typed: &mut [String; 3]) -> Vec<(&'static str, String)> {
    let mut set = Vec::new();
    for (i, key) in git::OWN.into_iter().enumerate() {
        typed[i] = typed[i].trim().to_string();
        if typed[i] != is[i] {
            is[i].clone_from(&typed[i]);
            set.push((key, typed[i].clone()));
        }
    }
    set
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_typed_for_git_is_handed_over_once() {
        let own = |s: [&str; 3]| s.map(String::from);
        let (mut is, mut typed) = (own(["Nora", "nora@example.org", ""]), own([" Zoe ", "nora@example.org", "main"]));
        assert_eq!(own_changes(&mut is, &mut typed), [(git::OWN[0], "Zoe".to_string()), (git::OWN[2], "main".to_string())]);
        assert!(own_changes(&mut is, &mut typed).is_empty());
        assert_eq!(typed[0], "Zoe");
    }
}
