//! The Windows Explorer switches: how Settings holds them, keeping the system in step with them, the page they're on,
//! and the same thing from the command line (`--restore-explorer`, for uninstalling).

use daleris_integration::deny;

use super::settings_page::{self, managed_note, switch_row_if, warn_icon, Forced, SUB};
use super::*;
use crate::integration::{self, Feature, Live};

/// What the command line asks the first window to show.
#[derive(Default)]
pub struct Wanted {
    pub dir: Option<PathBuf>,
    /// the name in `dir` to select
    pub select: Option<String>,
    pub this_pc: bool,
    /// what a website or the system has for Daleris: torrents and repositories
    pub offers: Vec<crate::links::Offer>,
    /// the id of a saved search
    pub search: Option<String>,
}

impl Settings {
    /// Every switch as it's set now, which policy has already had its say in.
    pub(super) fn explorer_switches(&self) -> Vec<(Feature, bool)> {
        vec![
            (Feature::Folders, self.exp_folders),
            (Feature::WinE, self.exp_win_e),
            (Feature::WinEHook, self.exp_win_e_hook),
            (Feature::Select, self.exp_select),
            (Feature::SingleWindow, self.exp_single && !self.no_tabs),
            (Feature::Dialogs, self.exp_dialogs),
            (Feature::DialogJump, self.exp_jump),
            (Feature::DialogLog, self.exp_dialog_log),
            // only for Win + E: nothing waits from sign-in otherwise
            (Feature::ReadyWindow, self.exp_ready && (self.exp_win_e || self.exp_win_e_hook)),
        ]
    }

    fn switch_mut(&mut self, f: Feature) -> &mut bool {
        match f {
            Feature::Folders => &mut self.exp_folders,
            Feature::WinE => &mut self.exp_win_e,
            Feature::WinEHook => &mut self.exp_win_e_hook,
            Feature::Select => &mut self.exp_select,
            Feature::SingleWindow => &mut self.exp_single,
            Feature::Dialogs => &mut self.exp_dialogs,
            Feature::DialogJump => &mut self.exp_jump,
            Feature::DialogLog => &mut self.exp_dialog_log,
            Feature::ReadyWindow => &mut self.exp_ready,
        }
    }

    /// What was just turned on, but couldn't be set up, doesn't stay on, so that the switch says what's true. `before` is
    /// what this window last set up: with nothing yet, no switch was just turned on, and the person's choices stay.
    fn turn_back(&mut self, wanted: &mut [(Feature, bool)], before: Option<&[(Feature, bool)]>) {
        let Some(before) = before else { return };
        for (f, on) in wanted.iter_mut() {
            let was_on = before.iter().any(|(g, o)| g == f && *o);
            if *on && !was_on && !policy::is_fixed(switch_key(*f)) {
                *self.switch_mut(*f) = false;
                *on = false;
            }
        }
    }
}

/// The settings file key of a switch.
pub(super) fn switch_key(f: Feature) -> &'static str {
    match f {
        Feature::Folders => "exp_folders",
        Feature::WinE => "exp_win_e",
        Feature::WinEHook => "exp_win_e_hook",
        Feature::Select => "exp_select",
        Feature::SingleWindow => "exp_single",
        Feature::Dialogs => "exp_dialogs",
        Feature::DialogJump => "exp_jump",
        Feature::DialogLog => "exp_dialog_log",
        Feature::ReadyWindow => "exp_ready",
    }
}

impl App {
    /// Once per frame: keeps the system matching the switches, however they changed (here, in another window, or by
    /// a policy, which is how a switch forced off gets removed while running and at the next start).
    pub(super) fn explorer_tick(&mut self, ctx: &egui::Context) {
        if self.picker.is_some() || !self.writes_settings() || integration::is_elevated() {
            return;
        }
        let wanted = (self.settings.explorer_switches(), self.settings.exp_exclude.clone());
        if !self.explorer_syncing && self.explorer_applied.as_ref() != Some(&wanted) {
            self.explorer_syncing = true;
            let ctx = ctx.clone();
            self.aside("explorer", move || (integration::sync(&wanted.0, &wanted.1), wanted), move |app, (done, wanted)| app.explorer_synced(&ctx, done, wanted));
        }
        self.take_requests();
        // the window in front is the one Ctrl + G goes by, when several are open
        if self.settings.exp_jump && ctx.input(|i| i.viewport().focused).unwrap_or(true) {
            let dir = self.tabs[self.active].dir().map(Path::to_path_buf);
            if self.jump_told != Some(dir.clone()) {
                integration::set_jump_folder(dir.as_deref());
                self.jump_told = Some(dir);
            }
        }
    }

    /// The system does what the switches in `wanted` say, or why it doesn't.
    fn explorer_synced(&mut self, ctx: &egui::Context, done: Result<(), String>, wanted: (Vec<(Feature, bool)>, String)) {
        self.explorer_syncing = false;
        if let Err(e) = done {
            self.toast(e, true);
            let mut applied = wanted;
            self.settings.turn_back(&mut applied.0, self.explorer_applied.as_ref().map(|(w, _)| w.as_slice()));
            self.save_settings();
            self.explorer_applied = Some(applied);
        } else {
            self.explorer_applied = Some(wanted);
        }
        self.explorer_status_at = None;
        self.explorer_processes(ctx);
    }

    /// What of the switches runs inside this process.
    #[cfg(windows)]
    fn explorer_processes(&mut self, ctx: &egui::Context) {
        if self.settings.exp_single && !self.settings.no_tabs {
            if self.requests.is_none() {
                self.serving.store(true, Ordering::SeqCst);
                self.requests = integration::serve_requests(ctx.clone(), self.serving.clone());
            }
        } else if self.requests.take().is_some() {
            self.serving.store(false, Ordering::SeqCst);
            integration::stop_serving();
        }
        // told again after any change of switches, as turning it off and on again wipes what it knew
        self.jump_told = None;
    }

    #[cfg(not(windows))]
    fn explorer_processes(&mut self, _: &egui::Context) {}

    /// Folders that new launches sent to this window.
    #[cfg(windows)]
    fn take_requests(&mut self) {
        use daleris_integration::pipe::Request;
        // new launches, through the shared pipe, and tabs other windows hand over, through this window's own
        let mut list: Vec<Request> = self.requests.as_ref().map(|rx| rx.try_iter().collect()).unwrap_or_default();
        list.extend(self.tab_requests.as_ref().map(|rx| rx.try_iter().collect::<Vec<_>>()).unwrap_or_default());
        for request in list {
            log::info!("a new launch asks this window for {}", crate::logging::private(format!("{request:?}")));
            match request {
                Request::Open(p) => {
                    let p = PathBuf::from(p);
                    if !self.settings.open_new_drives && super::is_new_drive(&p) {
                        log::info!("{} was just connected, and new drives don't open a tab", crate::logging::private(&p));
                        continue;
                    }
                    self.open_tab(Loc::Dir(p), true);
                }
                Request::Select(p) => {
                    let p = PathBuf::from(p);
                    // on its way here just as tabs were turned off: the folder still opens, with nothing selected
                    if let (Some(dir), true) = (p.parent(), self.settings.no_tabs) {
                        self.open_tab(Loc::Dir(dir.to_path_buf()), true);
                    } else if let Some(dir) = p.parent() {
                        self.open_tab(Loc::Dir(dir.to_path_buf()), true);
                        let tab = self.tabs.len() - 1;
                        self.tabs[tab].select_after_load = p.file_name().map(|n| n.to_string_lossy().into_owned());
                    }
                }
                Request::ThisPc => self.open_tab(Loc::ThisPc, true),
                Request::Show => {
                    let home = self.places.iter().find(|p| p.name == "Home").map(|p| p.path.clone()).unwrap_or_else(|| PathBuf::from("C:\\")); // i18n-ignore: a place name the code compares
                    self.open_tab(Loc::Dir(home), true);
                }
            }
        }
    }

    #[cfg(not(windows))]
    fn take_requests(&mut self) {}

    fn explorer_status(&mut self) -> &[(Feature, Live)] {
        if self.explorer_status_at.is_none_or(|t| t.elapsed() > Duration::from_secs(1)) {
            self.explorer_status_at = Some(Instant::now());
            self.explorer_live = Feature::ALL.iter().map(|&f| (f, integration::status(f))).collect();
        }
        &self.explorer_live
    }

    pub(super) fn page_explorer(&mut self, ui: &mut Ui, title: &str) {
        let enabled = !integration::is_elevated();
        let mut changed = false;
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(title).size(24.0).strong()).on_hover_text(tr("Make Daleris stand in for File Explorer. Each switch works on its own and is off until you turn it on. They only change your own account."));
            if !enabled {
                warn_icon(ui, tr("Daleris is running as administrator, so these can't be changed here. Run it normally."));
            }
        });
        ui.add_space(12.0);
        ui.add_enabled_ui(enabled, |ui| {
            settings_page::section(ui, tr("Folders"), "", |ui| {
                changed |= self.switch_card(ui, 0.0, Feature::Folders, tr("Open folders in Daleris"), tr("Double-clicking a folder on the desktop, opening one from Start, and what most apps do to open a folder, all come here."), Some(tr("Apps that start explorer.exe themselves can't be redirected and still open File Explorer. Places only Explorer can show, such as the Recycle Bin and Control Panel, go to it too.")));
                changed |= self.switch_card(ui, SUB, Feature::Select, tr("\"Show in folder\" selects the file"), tr("When an app shows a file in its folder through the Windows call for that, the file is selected here too."), Some(tr("Needs \"Open folders in Daleris\". It relies on undocumented Windows behaviour, so an update could stop it working: the folder would still open, with nothing selected. Apps that run explorer.exe /select still open File Explorer.")));
                changed |= self.switch_card(ui, 0.0, Feature::SingleWindow, tr("Open folders as tabs"), &format!("{}\n{}", tr("Open new folders as tabs in the running window"), tr("With this off, each folder opened from outside gets its own window.")), None);
            });
            settings_page::section(ui, "Win + E", "", |ui| { // i18n-ignore: the keys
                changed |= self.switch_card(ui, 0.0, Feature::WinE, tr("Win + E opens Daleris"), tr("Uses the setting Windows reads for this shortcut, like File Pilot's installer does."), Some(tr("Recent Windows builds can skip that setting. If Win + E still opens File Explorer, turn on the next switch as well.")));
                changed |= self.switch_card(ui, SUB, Feature::WinEHook, tr("Even when Windows ignores the setting"), tr("Runs a small background program from sign-in that watches for Win + E. Only that key combination is kept from Windows."), Some(tr("It's a system-wide keyboard hook, in a process of its own: nothing loads into other apps, but some anti-cheat software looks for hooks like this. Turn it off if a game complains.")));
                changed |= self.switch_card(ui, SUB, Feature::ReadyWindow, tr("Keep a window ready for Win + E"), tr("Win + E, and starting Daleris any other way, shows a window at once instead of loading everything first, which takes Windows a third of a second or more. One copy of Daleris waits out of sight from sign-in, drawing nothing; another takes its place each time. Only while a Win + E switch is on."), None);
            });
            settings_page::section(ui, tr("File dialogs"), "", |ui| {
                changed |= self.switch_card(ui, 0.0, Feature::Dialogs, tr("Open and Save dialogs use Daleris"), tr("When an app asks Windows for a modern file dialog, Daleris shows it instead, with any controls the app added, and goes back to the Windows dialog if anything goes wrong. Properties an app collects in the dialog, such as Office's Authors and Tags, can't be edited in Daleris."), Some(tr("This loads a Daleris DLL into the app that opens the dialog, and only then. Games, game launchers, anti-cheat and security software get the Windows dialog straight away, but the DLL is loaded for a moment to find that out, and it isn't signed, so antivirus may question it. Don't turn this on while you play games with strict anti-cheat if you'd rather not take any chance.")));
                changed |= self.exclusions_card(ui);
                changed |= self.switch_card(ui, SUB, Feature::DialogLog, tr("Log file dialog decisions"), tr("Writes down every app that asks for a file dialog, whether Daleris showed it, and why not if it didn't: the controls the app added, and any interface it asked for that Daleris doesn't know."), Some(tr("Use this to find out why an app, such as Office, still shows the Windows dialog. If an app doesn't appear in the log at all, it never asked Windows for this kind of dialog. Apps that run in a sandbox, as some Microsoft Store apps do, keep the Windows dialog. Windows may keep what Store apps write in their own copy of this folder, under %LOCALAPPDATA%\\Packages.")));
                self.dialog_log_buttons(ui);
                changed |= self.switch_card(ui, 0.0, Feature::DialogJump, tr("Ctrl + G in Windows file dialogs"), tr("While a Windows Open, Save or folder dialog is in front, Ctrl + G takes it to the folder Daleris is showing, and keeps the name you typed. Works in every app, and loads nothing into it."), Some(tr("A small background program from sign-in watches which window is in front, and has Ctrl + G only while a file dialog is. It tells you if Daleris isn't open or the dialog can't be reached, as with apps running as administrator. Its log is dialog-jump.log, next to the file below.")));
            });
        });
        if settings_page::button(ui, None, tr("Restore File Explorer"), true).on_hover_text(tr("Turns all of the above off and removes everything Daleris wrote, and nothing else. It's what uninstalling does, and it's the same as running daleris --restore-explorer.")).clicked() {
            self.restore_explorer();
            changed = true;
        }
        if changed {
            self.save_settings();
        }
    }

    fn dialog_log_buttons(&mut self, ui: &mut Ui) {
        let Some(file) = integration::dialog_log_file() else { return };
        let path = file.display().to_string();
        let there = file.is_file();
        let (mut open, mut clear) = (false, false);
        settings_page::row(ui, SUB, tr("Log"), None, &path, |ui| {
            clear = settings_page::button(ui, None, tr("Clear it"), there).clicked();
            let b = settings_page::button(ui, None, tr("Open the log"), there).on_disabled_hover_text(tr("Nothing logged yet"));
            open = b.clicked();
            b
        });
        if open {
            shell::open(&file);
        }
        if clear {
            let _ = std::fs::remove_file(&file);
        }
    }

    fn restore_explorer(&mut self) {
        // not the ready window's switch: it's on by default and does nothing without Win + E
        for f in Feature::ALL.into_iter().filter(|f| *f != Feature::ReadyWindow) {
            if !policy::is_fixed(switch_key(f)) {
                *self.settings.switch_mut(f) = false;
            }
        }
        integration::restore();
        self.explorer_applied = None;
        self.toast(tr("File Explorer is back"), false);
    }

    /// One switch: its name, what it does in the tooltip, and a warning icon only when it's on but not doing its job.
    fn switch_card(&mut self, ui: &mut Ui, indent: f32, f: Feature, title: &str, plain: &str, warning: Option<&str>) -> bool {
        let key = switch_key(f);
        let live = self.explorer_status().iter().find(|(g, _)| *g == f).map(|(_, l)| l.clone()).unwrap_or(Live::Off);
        let tip = match warning {
            Some(w) => format!("{plain}\n\n{w}"),
            None => plain.to_string(),
        };
        // each of these does nothing without the ones named: shown off then, its own choice kept
        let set = &self.settings;
        let off = tr("Off");
        let forced = match f {
            Feature::ReadyWindow => Forced::off(!(set.exp_win_e || set.exp_win_e_hook), &[(tr("Win + E opens Daleris"), off), (tr("Even when Windows ignores the setting"), off)]),
            Feature::SingleWindow => Forced::off(set.no_tabs, &[(tr("Tabs and windows"), tr("No tabs"))]),
            Feature::Select => Forced::off(!set.exp_folders, &[(tr("Open folders in Daleris"), off)]),
            Feature::DialogLog => Forced::off(!set.exp_dialogs, &[(tr("Open and Save dialogs use Daleris"), off)]),
            _ => None,
        };
        let problem = match &live {
            Live::Problem(text) => Some(text.as_str()),
            _ => None,
        };
        switch_row_if(ui, indent, forced, self.settings.switch_mut(f), key, title, &tip, problem)
    }

    fn exclusions_card(&mut self, ui: &mut Ui) -> bool {
        let fixed = policy::is_fixed("exp_exclude");
        let mut changed = false;
        let (programs, folders) = (deny::ALWAYS_LEFT_ALONE.join(", "), deny::GAME_FOLDERS.join(" "));
        let modules = deny::WATCHFUL_MODULES.join(", ");
        let always = format!(
            "{}\n\n{}\n\n{}\n\n{}\n\n{}",
            tr("Always left alone"),
            trf!("Programs: {list}", list = programs),
            trf!("Anything in these folders: {list}", list = folders),
            trf!("Anything with these loaded: {list}", list = modules),
            tr("So is anything running as administrator or in a sandbox.")
        );
        let label = tr("Apps that keep the Windows dialog");
        let tip = format!("{}\n\n{always}", tr("Program names or folders, separated by | such as notepad++.exe | C:\\Tools\\."));
        settings_page::row(ui, SUB, label, None, &tip, |ui| {
            if fixed {
                managed_note(ui);
            }
            let width = (ui.available_width() * 0.45).clamp(120.0, 280.0);
            let field = ui.add_enabled(!fixed, egui::TextEdit::singleline(&mut self.settings.exp_exclude).desired_width(width).min_size(vec2(0.0, 30.0)).align(egui::Align2::LEFT_CENTER));
            field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, !fixed, label));
            changed = field.changed();
            field
        });
        changed
    }
}

/// What `--browsers` was told, for every start from now on.
pub fn set_browser_downloads(on: bool) {
    let mut s = Settings::load();
    s.browser_downloads = on;
    let tabs = s.tabs.clone();
    s.save(&tabs);
}

/// Windows-side command-line runs, which do their job without a window. The exit code if this was one.
pub fn handle_integration_command() -> Option<i32> {
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    match args.first().map(String::as_str) {
        // Used by the installers, and for anyone whose folders got stuck. Removes what's ours, and only that.
        Some("--restore-explorer") => {
            let mut s = Settings::load();
            let any_on = s.explorer_switches().iter().any(|(_, on)| *on) || s.torrents_links;
            integration::restore();
            if let Err(e) = crate::links::set(false) {
                log::warn!("couldn't take back what opens torrents: {}", crate::logging::private(e));
            }
            s.torrents_links = false;
            // Otherwise the next start would put it all back. No settings file needs making for this.
            if any_on {
                for f in Feature::ALL.into_iter().filter(|f| *f != Feature::ReadyWindow) {
                    *s.switch_mut(f) = false;
                }
                let tabs = s.tabs.clone();
                s.save(&tabs);
            }
            println!("restored"); // i18n-ignore: output for installers and scripts
            Some(0)
        }
        // For tests and scripts: the same as the switches in Settings.
        Some("--integration") => {
            let mut s = Settings::load();
            for pair in args[1..].chunks(2) {
                let (Some(f), Some(on)) = (Feature::from_id(&pair[0]), pair.get(1)) else {
                    eprintln!("usage: --integration <switch> on|off ..."); // i18n-ignore: output for scripts
                    return Some(2);
                };
                *s.switch_mut(f) = on == "on";
            }
            s.enforce(&policy::current());
            let result = integration::sync(&s.explorer_switches(), &s.exp_exclude);
            let tabs = s.tabs.clone();
            s.save(&tabs);
            match result {
                Ok(()) => {
                    print_status();
                    Some(0)
                }
                Err(e) => {
                    println!("error: {e}"); // i18n-ignore: output for scripts
                    Some(1)
                }
            }
        }
        Some("--integration-status") => {
            print_status();
            Some(0)
        }
        _ => None,
    }
}

fn print_status() {
    for f in Feature::ALL {
        println!("{}: {:?}", f.id(), integration::status(f));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_switch_is_off_until_someone_turns_it_on() {
        let s = Settings::defaults();
        assert!(s.explorer_switches().iter().all(|(_, on)| !on));
        assert!(s.exp_exclude.is_empty());
    }

    #[test]
    fn every_switch_has_a_settings_value_a_policy_can_fix() {
        let mut s = Settings::defaults();
        for f in Feature::ALL {
            let key = switch_key(f);
            assert!(policy::covers(key), "no policy for {key}");
            assert!(s.set_value(key, "1"), "{key} isn't a settings value");
            assert!(*s.switch_mut(f), "{key} doesn't set its switch");
            assert!(s.value_lines().iter().any(|(k, v)| *k == key && v == "1"), "{key} isn't written");
        }
        assert!(policy::covers("exp_exclude"));
        assert!(s.set_value("exp_exclude", "a.exe"));
        assert_eq!(s.exp_exclude, "a.exe");
    }

    #[test]
    fn a_failed_start_leaves_the_switches_alone() {
        let mut s = Settings::defaults();
        (s.exp_folders, s.exp_win_e) = (true, true);
        let mut wanted = s.explorer_switches();
        s.turn_back(&mut wanted, None);
        assert!(s.exp_folders && s.exp_win_e);
        assert_eq!(wanted, s.explorer_switches(), "or it would be tried again in every frame");
        // turned on in this window, which didn't work
        let mut before = wanted.clone();
        before[1].1 = false;
        s.turn_back(&mut wanted, Some(&before));
        assert!(s.exp_folders && !s.exp_win_e);
    }

    #[test]
    fn the_policy_names_match_on_both_sides() {
        for f in Feature::ALL {
            assert_eq!(policy::name_of(switch_key(f)), Some(f.policy_name()));
        }
    }
}
