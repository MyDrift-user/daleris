//! Settings > Check files, and opening files in Windows Sandbox. What does it is in `crate::check`.

use super::settings_page::{button, row, section, switch_row, switch_row_if, Forced};
use super::*;
use crate::check::{self, Sandbox};

/// Why there's no sandbox to open something in.
pub(super) fn why_not() -> &'static str {
    match check::sandbox() {
        Sandbox::Ready => "",
        Sandbox::Off => tr("This needs Windows Sandbox. Settings > Check files switches it on."),
        Sandbox::Never => tr("This needs Windows Sandbox, which Windows Home doesn't have."),
    }
}

impl App {
    pub(super) fn open_in_sandbox(&self, paths: Vec<PathBuf>) {
        let network = self.settings.sandbox_network;
        // a copy, where it takes one, can be a while
        self.aside("sandbox", move || check::open_in_sandbox(&paths, network), |app, done| {
            if let Err(e) = done {
                app.toast(trf!("Windows Sandbox couldn't be opened: {error}", error = e), true);
            }
        });
    }

    pub(super) fn page_check(&mut self, ui: &mut Ui) {
        let mut ch = false;
        section(ui, tr("Downloads"), "", |ui| {
            ch |= switch_row(ui, 0.0, &mut self.settings.check_downloads, "check_downloads", tr("Check with Microsoft Defender"), tr("Each download is looked at before it's there under its name. One with something in it is taken away. Nothing found is no promise that it's harmless."), None);
        });
        section(ui, tr("Windows Sandbox"), tr("A Windows of its own in a window, which forgets everything when it's closed. \"Open in sandbox\" in the right-click menu opens a file there. It can read that file and nothing else of this PC."), |ui| {
            let is = check::sandbox();
            let mut on = false;
            if is != Sandbox::Ready {
                let asked = self.sandbox_asked;
                row(ui, 0.0, tr("Windows Sandbox"), None, if is == Sandbox::Never { why_not() } else { tr("Windows asks for an administrator, and has it after a restart.") }, |ui| {
                    let b = button(ui, None, if asked { tr("Restart Windows") } else { tr("Switch on") }, is == Sandbox::Off && !asked);
                    on = b.clicked();
                    b
                });
            }
            let off = || Forced::off(is != Sandbox::Ready, &[(tr("Windows Sandbox"), tr("Off"))]);
            ch |= switch_row_if(ui, 0.0, off(), &mut self.settings.sandbox_network, "sandbox_network", tr("Internet in the sandbox"), tr("Some programs don't install without it. What's opened there can then reach the internet and your network."), None);
            if on {
                self.sandbox_asked = true;
                self.aside("sandbox-on", check::switch_sandbox_on, |app, done| match done {
                    Ok(()) => app.toast(tr("Windows Sandbox is there after a restart of Windows"), false),
                    Err(e) => {
                        app.sandbox_asked = false;
                        app.toast(trf!("Windows Sandbox couldn't be switched on: {error}", error = e), true);
                    }
                });
            }
        });
        if ch {
            self.save_settings();
        }
    }
}
