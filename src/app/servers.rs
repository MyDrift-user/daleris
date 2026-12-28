//! Folders on servers in the window: adding one, signing in, saying which server is the right one, and putting a file
//! back that was opened from there. `crate::remote` does the talking.

use super::*;
use super::chrome::text_menu;
use super::settings_page::{button, segments, toggle};
use crate::remote::{self, Access, Place as Server, Scheme, Site, Trouble, opened};

const SMB: usize = 0;
const SFTP: usize = 1;
const FTP: usize = 2;
const DAV: usize = 3;

/// "Add a network place", or the same for one that's there already.
pub(super) struct PlaceDialog {
    /// one of the above
    kind: usize,
    /// which encryption, as an index into what the kind offers
    lock: usize,
    host: String,
    port: String,
    folder: String,
    name: String,
    user: String,
    word: String,
    key: String,
    keep: bool,
    letter: char,
    /// the one that's changed
    old: Option<Server>,
    focus: bool,
    /// the attempt that's on its way
    busy: Option<u64>,
    failed: Option<String>,
    /// the server didn't answer, which is no reason not to add it
    away: bool,
    word_wrong: bool,
    /// the server that was tried, and how it let us in before
    had: Option<(Site, Access)>,
}

/// Something about a server that a person has to decide.
pub(super) struct ServerAsk {
    site: Site,
    what: Trouble,
    user: String,
    word: String,
    keep: bool,
    focus: bool,
    then: Box<dyn FnOnce(&mut App) + Send>,
    /// goes on otherwise, when it's a no
    no: Box<dyn FnOnce(&mut App) + Send>,
}

/// A copy that was saved, and how the file on the server stands to it.
pub(super) struct PutBack {
    it: opened::Opened,
    /// what somebody else made of it meanwhile
    theirs: Option<remote::Found>,
    /// it isn't on the server any more
    gone: bool,
}

fn forget_pins(all: &mut [Server], fine: &[Site]) {
    for p in all.iter_mut().filter(|p| remote::of(&p.at).is_some_and(|(s, _)| fine.contains(&s))) {
        p.pin = None;
    }
}

/// Whether places on this server keep their password, as someone just chose. True if that changes any.
fn keep_as_chosen(all: &mut [Server], site: &Site, keep: bool) -> bool {
    let mut other = false;
    for p in all.iter_mut().filter(|p| p.keep != keep && remote::of(&p.at).is_some_and(|(s, _)| s == *site)) {
        (p.keep, other) = (keep, true);
    }
    other
}

type Then = Box<dyn FnOnce(&mut App, PathBuf) + Send>;

/// What the window keeps for all of this.
#[derive(Default)]
pub(super) struct Servers {
    pub adding: Option<Box<PlaceDialog>>,
    pub asked: Option<ServerAsk>,
    /// saved copies to ask about, the first is on the screen
    pub back: Vec<PutBack>,
    /// files on their way here to be opened, by the number of the job
    pub opening: Vec<(u64, opened::Opened, Then)>,
    looking: Option<Instant>,
    attempts: u64,
}

impl PlaceDialog {
    fn new() -> PlaceDialog {
        PlaceDialog {
            kind: SMB,
            lock: 0,
            host: String::new(),
            port: String::new(),
            folder: String::new(),
            name: String::new(),
            user: String::new(),
            word: String::new(),
            key: String::new(),
            keep: true,
            letter: 'Z',
            old: None,
            focus: true,
            busy: None,
            failed: None,
            away: false,
            word_wrong: false,
            had: None,
        }
    }

    fn of(p: &Server) -> PlaceDialog {
        let mut d = PlaceDialog::new();
        if let Some((site, at)) = remote::of(&p.at) {
            d.take_site(&site, &at);
        }
        d.name.clone_from(&p.name);
        d.key = p.key.as_ref().map(|k| k.display().to_string()).unwrap_or_default();
        (d.keep, d.old) = (p.keep, Some(p.clone()));
        d
    }

    fn scheme(&self) -> Option<Scheme> {
        match (self.kind, self.lock) {
            (SFTP, _) => Some(Scheme::Sftp),
            (FTP, 0) => Some(Scheme::FtpExplicit),
            (FTP, 1) => Some(Scheme::FtpImplicit),
            (FTP, _) => Some(Scheme::FtpPlain),
            (DAV, 0) => Some(Scheme::Dav),
            (DAV, _) => Some(Scheme::DavPlain),
            _ => None,
        }
    }

    fn take_site(&mut self, site: &Site, at: &str) {
        (self.kind, self.lock) = match site.scheme {
            Scheme::Sftp => (SFTP, 0),
            Scheme::FtpExplicit => (FTP, 0),
            Scheme::FtpImplicit => (FTP, 1),
            Scheme::FtpPlain => (FTP, 2),
            Scheme::Dav => (DAV, 0),
            Scheme::DavPlain => (DAV, 1),
        };
        self.host.clone_from(&site.host);
        self.port = site.port.to_string();
        if !site.user.is_empty() {
            self.user.clone_from(&site.user);
        }
        if !at.is_empty() {
            self.folder = remote::says(at);
        }
    }

    /// Another kind or encryption was chosen: the usual port comes along, one someone chose stays.
    fn choose(&mut self, kind: usize, lock: usize) {
        let usual = self.scheme().map(|s| s.port().to_string()).unwrap_or_default();
        let own = !self.port.is_empty() && self.port != usual;
        (self.kind, self.lock) = (kind, lock);
        if let (false, Some(s)) = (own, self.scheme()) {
            self.port = s.port().to_string();
        }
        self.failed = None;
    }

    /// An address in the server field fills in the rest: `sftp://me@host/dir`, `\\server\share`, or `host/dir`.
    fn take_address(&mut self) {
        let text = self.host.trim().to_string();
        if let Some((site, at)) = remote::typed(&text) {
            return self.take_site(&site, &at);
        }
        let share = text.strip_prefix("smb://").or_else(|| text.strip_prefix(r"\\"));
        if let Some(rest) = share {
            self.choose(SMB, 0);
            let (front, share) = rest.split_once(['/', '\\']).unwrap_or((rest, ""));
            let (user, host) = front.rsplit_once('@').unwrap_or(("", front));
            if !user.is_empty() {
                self.user = user.to_string();
            }
            (self.host, self.folder) = (host.to_string(), share.trim_end_matches(['/', '\\']).to_string());
        } else if let (Some(scheme), true) = (self.scheme(), text.contains(['/', '@'])) {
            // the kind is chosen already, whatever `typed` would take it for
            if let Some((site, at)) = remote::typed(&format!("{}://{text}", scheme.word())) {
                let (port, chosen) = (self.port.clone(), text.contains(':'));
                self.take_site(&Site { scheme, ..site }, &at);
                if !chosen {
                    self.port = port;
                }
            }
        }
    }

    /// The server this describes; None while something is missing.
    fn site(&self) -> Option<Site> {
        let scheme = self.scheme()?;
        let host = self.host.trim();
        let host = if host.matches(':').count() > 1 && !host.starts_with('[') { format!("[{host}]") } else { host.to_string() };
        if host.contains(['/', '@']) {
            return None;
        }
        let port = if self.port.trim().is_empty() { scheme.port() } else { self.port.trim().parse().ok().filter(|p| *p > 0)? };
        let (site, _) = remote::of(Path::new(&format!("{}://{host}", scheme.word())))?;
        let user = self.user.trim().to_string();
        (!user.contains(char::is_control)).then_some(Site { user, port, ..site })
    }

    fn at(&self) -> Option<String> {
        remote::folder(self.folder.trim().replace('\\', if self.kind == SMB { "/" } else { "\\" }).as_bytes())
    }

    fn ready(&self) -> bool {
        if self.kind == SMB {
            return !self.host.trim().is_empty() && (!self.folder.trim().is_empty() || self.host.contains("://"));
        }
        self.site().is_some() && self.at().is_some()
    }

    /// As it goes to the settings, opening in `at`.
    fn place(&self, site: &Site, at: &str) -> Server {
        let name = if self.name.trim().is_empty() { site.host.clone() } else { self.name.trim().replace(char::is_control, " ") };
        let key = Some(self.key.trim()).filter(|k| !k.is_empty() && self.kind == SFTP).map(|k| PathBuf::from(expand_env(k)));
        // a certificate someone said yes to belongs to that server
        let pin = remote::access(site).pin;
        Server { name, at: site.path(at), key, pin, keep: self.keep }
    }
}

/// The names of the four and what each is for.
fn kinds() -> [(&'static str, &'static str); 4] {
    [
        ("SMB", tr("Windows shares, a NAS, Samba")),
        ("SFTP", tr("Files over SSH, as Linux servers have it")),
        ("FTP", tr("The old way to websites and scanners, encrypted where the server can")),
        ("WebDAV", tr("Nextcloud, ownCloud and other web servers")), // i18n-ignore: a protocol's name
    ]
}

impl App {
    /// The dialog for a new place. `test`: a kind and an address to begin with, from the test hook.
    pub(super) fn add_place(&mut self, test: Option<&str>) {
        let mut d = PlaceDialog::new();
        d.letter = ('D'..='Z').rev().find(|l| !self.drives.iter().any(|x| x.letter == *l)).unwrap_or('Z');
        if let Some((kind, address)) = test.map(|t| t.split_once(',').unwrap_or((t, ""))) {
            d.choose(kind.parse().unwrap_or(SMB).min(DAV), 0);
            d.host = address.to_string();
            d.take_address();
        }
        self.servers.adding = Some(Box::new(d));
    }

    pub(super) fn edit_place(&mut self, at: &Path) {
        if let Some(p) = self.settings.servers.iter().find(|p| fsx::same_path(&p.at, at)) {
            self.servers.adding = Some(Box::new(PlaceDialog::of(p)));
        }
    }

    /// Changes the list of places as it is now, which another window may have added to since this one read it.
    fn change_places(&mut self, change: impl FnOnce(&mut Vec<Server>)) {
        if self.writes_settings() {
            self.settings.servers = Settings::load().servers;
        }
        let before = self.settings.servers.clone();
        change(&mut self.settings.servers);
        let now = &self.settings.servers;
        remote::learn(now);
        // passwords nothing uses any more go
        for old in before.iter().filter(|p| !now.contains(p)) {
            let (old, now) = (old.clone(), now.clone());
            bg::spawn("forget", move || remote::release(&old, &now));
        }
        self.save_settings();
    }

    /// Takes all of them away, with their passwords.
    pub(super) fn forget_places(&mut self) {
        self.change_places(Vec::clear);
    }

    pub(super) fn remove_place(&mut self, at: &Path) {
        let at = at.to_path_buf();
        self.change_places(|all| all.retain(|p| !fsx::same_path(&p.at, &at)));
    }

    fn save_place(&mut self, new: Server, old: Option<Server>) {
        self.change_places(|all| {
            let site = remote::of(&new.at).map(|s| s.0);
            // one server and user has one key file and one certificate, whichever of its places they were given for
            for p in all.iter_mut().filter(|p| remote::of(&p.at).map(|s| s.0) == site) {
                (p.key, p.pin) = (new.key.clone(), new.pin.clone());
            }
            let is = |p: &Server, o: &Path| fsx::same_path(&p.at, o);
            match all.iter().position(|p| old.as_ref().is_some_and(|o| is(p, &o.at))).or_else(|| all.iter().position(|p| is(p, &new.at))) {
                Some(i) => all[i] = new,
                None => all.push(new),
            }
        });
    }

    /// Signs in with what the dialog says, and saves the place once that worked.
    fn try_place(&mut self, d: &mut PlaceDialog) {
        if d.had.as_ref().is_some_and(|(s, _)| Some(s) != d.site().as_ref()) {
            self.untry_place(d);
        }
        if d.kind == SMB {
            return self.connect_share(d);
        }
        let (Some(site), Some(at)) = (d.site(), d.at()) else { return };
        let p = d.place(&site, &at);
        let had = remote::access(&site);
        d.had.get_or_insert_with(|| (site.clone(), had.clone()));
        let same_key = had.key == p.key;
        // an empty field leaves the password that's there
        let good = d.word.is_empty() && same_key && had.good;
        let word = if d.word.is_empty() && same_key { had.word } else { Some(d.word.clone()).filter(|w| !w.is_empty()) };
        self.servers.attempts += 1;
        let n = self.servers.attempts;
        (d.busy, d.failed, d.away, d.word_wrong) = (Some(n), None, false, false);
        let access = Access { word, key: p.key.clone(), pin: p.pin.clone(), keep: p.keep, stored: false, good };
        let s = site.clone();
        let job = move || {
            remote::set_access(&s, access);
            remote::try_out(&s, &at)
        };
        // on no lane: one that doesn't answer mustn't hold up the next try with another address
        self.aside("try-place", job, move |app, r| {
            let Some(mut d) = app.servers.adding.take_if(|d| d.busy == Some(n)) else { return };
            d.busy = None;
            match r {
                Ok(at) => app.placed(*d, &site, &at),
                Err(e) => {
                    match remote::trouble_in(&e).cloned() {
                        Some(t @ (Trouble::NewHost { .. } | Trouble::OtherHost { .. } | Trouble::Revoked { .. } | Trouble::HostList { .. } | Trouble::Certificate { .. })) => {
                            app.servers.adding = Some(d);
                            app.ask_about(site, t, |app| app.acts.push(Act::PlaceAgain), |_| {});
                            return;
                        }
                        Some(Trouble::SignIn { .. } | Trouble::KeyLocked { .. }) => (d.word_wrong, d.failed) = (true, Some(e.to_string())),
                        Some(Trouble::NoTls) => d.failed = Some(tr("The server offers no encryption. To go on without, choose Unencrypted").into()),
                        Some(_) => d.failed = Some(e.to_string()),
                        None => {
                            d.away = e.kind() != std::io::ErrorKind::NotFound;
                            d.failed = Some(e.to_string());
                        }
                    }
                    app.servers.adding = Some(d);
                }
            }
        });
    }

    /// What was tried in vain is forgotten, and a place that got in before still does.
    fn untry_place(&self, d: &mut PlaceDialog) {
        if let Some((site, had)) = d.had.take() {
            let now = self.settings.servers.clone();
            bg::spawn("forget", move || remote::take_back(&site, had, &now));
        }
    }

    /// It's a place now: into the settings, and on the screen.
    fn placed(&mut self, d: PlaceDialog, site: &Site, at: &str) {
        let p = d.place(site, at);
        let to = p.at.clone();
        let new = d.old.is_none();
        self.save_place(p, d.old);
        self.say_if_not_kept();
        if new {
            self.acts.push(Act::Navigate(Loc::Dir(to)));
        }
    }

    /// The accept button of a question about the server brought us back here.
    pub(super) fn place_again(&mut self) {
        if let Some(mut d) = self.servers.adding.take() {
            self.try_place(&mut d);
            self.servers.adding = Some(d);
        }
    }

    pub(super) fn say_if_not_kept(&mut self) {
        // servers that have a certificate the system trusts by now
        let fine = remote::unpinned();
        if self.settings.servers.iter().any(|p| p.pin.is_some() && remote::of(&p.at).is_some_and(|(s, _)| fine.contains(&s))) {
            self.change_places(move |all| forget_pins(all, &fine));
        }
        if remote::not_kept() {
            self.toast(tr("There's no password store on this PC. Daleris knows the password until it's closed"), false);
        }
    }

    /// A share gets a drive letter from Windows, or is mounted by the desktop.
    fn connect_share(&mut self, d: &mut PlaceDialog) {
        #[cfg(windows)]
        {
            self.servers.attempts += 1;
            let n = self.servers.attempts;
            (d.busy, d.failed) = (Some(n), None);
            let share = format!(r"\\{}\{}", d.host.trim().trim_matches('\\'), d.folder.trim().trim_matches(['\\', '/']).replace('/', "\\"));
            let (letter, user, word, keep) = (d.letter, d.user.trim().to_string(), d.word.clone(), d.keep);
            self.aside("map-drive", move || shell::map_drive(letter, &share, &user, &word, keep), move |app, r| {
                let Some(mut d) = app.servers.adding.take_if(|d| d.busy == Some(n)) else { return };
                match r {
                    Ok(p) => {
                        app.refresh_drives();
                        app.acts.push(Act::Navigate(Loc::Dir(p)));
                    }
                    Err(e) => {
                        (d.busy, d.failed) = (None, Some(e));
                        app.servers.adding = Some(d);
                    }
                }
            });
        }
        #[cfg(not(windows))]
        {
            let host = d.host.trim();
            let url = if host.contains("://") { host.to_string() } else { format!("smb://{host}/{}", d.folder.trim().trim_matches(['\\', '/']).replace('\\', "/")) };
            self.acts.push(Act::ConnectServer(url, d.user.trim().to_string(), std::mem::take(&mut d.word)));
            d.busy = Some(0);
        }
    }

    pub(super) fn place_dialog(&mut self, ctx: &egui::Context) {
        // a question about the server is in front of it
        if self.servers.asked.is_some() {
            return;
        }
        let Some(mut d) = self.servers.adding.take() else { return };
        // from one line to the next
        const STEP: f32 = 37.0;
        let (mut go, mut cancel, mut pick, mut classic) = (false, false, false, false);
        let used: Vec<char> = self.drives.iter().map(|x| x.letter.to_ascii_uppercase()).collect();
        let says = |d: &PlaceDialog| (d.kind, d.lock, [&d.host, &d.port, &d.folder, &d.user, &d.word, &d.key].map(String::clone));
        let before = says(&d);
        let modal = egui::Modal::new(egui::Id::unique("add_place")).frame(ops::dialog_frame(ctx)).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 100.0).clamp(400.0, 520.0));
            ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0_f32, LINE());
            ui.label(egui::RichText::new(if d.old.is_some() { tr("Change network place") } else { tr("Add a network place") }).size(16.0).strong());
            ui.add_space(12.0);
            let names = [tr("Server"), tr("Port"), tr("Shared folder"), tr("Folder"), tr("User name"), tr("Password"), tr("Key file"), tr("Encryption"), tr("Drive letter"), tr("Name")];
            let label_w = names.iter().map(|l| text_w(ui, l, 13.5)).fold(0.0, f32::max) + 16.0;
            ui.add_enabled_ui(d.busy.is_none(), |ui| {
                let line = |ui: &mut Ui, label: &str, tip: &str, control: &mut dyn FnMut(&mut Ui)| {
                    ui.allocate_ui_with_layout(vec2(ui.available_width(), 30.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let (r, resp) = ui.allocate_exact_size(vec2(label_w - 8.0, by_look(30.0, 32.0)), Sense::hover());
                        ui.painter().text(r.left_center(), Align2::LEFT_CENTER, label, FontId::proportional(13.5), TEXT());
                        if !tip.is_empty() {
                            resp.on_hover_text(tip);
                        }
                        control(ui);
                    });
                    ui.add_space(STEP - 30.0 - ui.spacing().item_spacing.y);
                };
                let field = |ui: &mut Ui, text: &mut String, width: f32, hint: &str, name: &str| {
                    let r = ui.add(egui::TextEdit::singleline(text).hint_text(hint).desired_width(width).min_size(vec2(0.0, 30.0)).align(Align2::LEFT_CENTER));
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, name));
                    text_menu(ui, &r, text);
                    r
                };
                // the choice goes over the whole width, as everything below depends on it
                ui.allocate_ui_with_layout(vec2(ui.available_width(), 30.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add_enabled_ui(d.old.is_none(), |ui| {
                        if let (_, Some(k)) = segments(ui, &kinds().map(|k| k.0), &kinds().map(|k| k.1), d.kind, Some(ui.available_width())) {
                            d.choose(k, 0);
                        }
                    });
                });
                ui.add_space(10.0);
                let top = ui.cursor().top();
                let (kind, smb) = (d.kind, d.kind == SMB);
                let port_w = text_w(ui, tr("Port"), 13.5) + 8.0 + 68.0;
                let tip = match kind {
                    SMB if cfg!(windows) => tr("Its name or address. \\\\server\\share fills in the share too"),
                    SMB => tr("Its name or address. smb://server/share fills in the rest, and other addresses such as nfs://server/export work too"),
                    _ => tr("Its name or address. A whole address such as sftp://user@server/folder fills in the rest"),
                };
                line(ui, tr("Server"), tip, &mut |ui| {
                    let before = d.host.len();
                    let w = ui.available_width() - if smb { 0.0 } else { port_w + 8.0 };
                    let r = field(ui, &mut d.host, w, "", tr("Server"));
                    if std::mem::take(&mut d.focus) {
                        r.request_focus();
                    }
                    // pasted, or typed to its end
                    if (r.changed() && d.host.len() > before + 1) || r.lost_focus() {
                        d.take_address();
                    }
                    if !smb {
                        let (r, _) = ui.allocate_exact_size(vec2(port_w - 76.0, by_look(30.0, 32.0)), Sense::hover());
                        ui.painter().text(r.left_center(), Align2::LEFT_CENTER, tr("Port"), FontId::proportional(13.5), TEXT());
                        field(ui, &mut d.port, 68.0, "", tr("Port"));
                    }
                });
                if smb {
                    line(ui, tr("Shared folder"), "", &mut |ui| _ = field(ui, &mut d.folder, ui.available_width(), "", tr("Shared folder")));
                } else {
                    let tip = if kind == DAV { tr("Where to start on the server. Left empty, Daleris finds the files of Nextcloud and ownCloud by itself") } else { tr("Where to start on the server. Left empty, it's the folder the server gives") };
                    line(ui, tr("Folder"), tip, &mut |ui| _ = field(ui, &mut d.folder, ui.available_width(), tr("optional"), tr("Folder")));
                }
                let hint = if kind == FTP { "anonymous" } else if kind == SFTP || smb { "" } else { tr("optional") };
                line(ui, tr("User name"), "", &mut |ui| _ = field(ui, &mut d.user, ui.available_width(), hint, tr("User name")));
                let tip = match kind {
                    SFTP => tr("The account's, or the key file's when there's one. Left empty, the SSH agent and the usual keys in ~/.ssh are tried"),
                    DAV => tr("Nextcloud and ownCloud have passwords for apps under Settings > Security, which are safer here than your own"),
                    _ => "",
                };
                line(ui, tr("Password"), tip, &mut |ui| {
                    let hint = if d.old.is_some() && d.word.is_empty() { tr("unchanged") } else { "" };
                    let r = ui.add(egui::TextEdit::singleline(&mut d.word).password(true).hint_text(hint).desired_width(ui.available_width()).min_size(vec2(0.0, 30.0)).align(Align2::LEFT_CENTER));
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, tr("Password")));
                    if d.word_wrong {
                        ui.painter().rect_stroke(r.rect, CornerRadius::same(R_ROW()), Stroke::new(1.0_f32, WARN()), StrokeKind::Inside);
                    }
                });
                match kind {
                    SFTP => line(ui, tr("Key file"), tr("A private key for SSH, such as id_ed25519 or a .ppk of PuTTY"), &mut |ui| {
                        let w = ui.available_width() - 40.0;
                        field(ui, &mut d.key, w, tr("optional"), tr("Key file"));
                        pick = icon_button_sized(ui, I_FOLDER, vec2(32.0, 30.0), tr("Choose file…"), true).clicked();
                    }),
                    FTP | DAV => {
                        let open = tr("Everyone on the way can read the password and the files");
                        let (names, tips): (&[&str], &[&str]) = if kind == FTP {
                            (&[tr("TLS"), tr("TLS from the start"), tr("Unencrypted")], &[tr("Asked for right after connecting, which nearly all servers do"), tr("An older way, on port 990"), open])
                        } else {
                            (&[tr("TLS"), tr("Unencrypted")], &["https", open])
                        };
                        line(ui, tr("Encryption"), "", &mut |ui| {
                            if let (_, Some(l)) = segments(ui, names, tips, d.lock, None) {
                                d.choose(kind, l);
                            }
                        });
                    }
                    _ if cfg!(windows) => line(ui, tr("Drive letter"), "", &mut |ui| {
                        let all: Vec<char> = ('D'..='Z').rev().filter(|l| !used.contains(l)).collect();
                        let items: Vec<(String, bool)> = all.iter().map(|l| (format!("{l}:"), true)).collect();
                        let at = all.iter().position(|l| *l == d.letter);
                        if let (_, Some(i)) = field_dropdown(ui, "place-letter", 90.0, &format!("{}:", d.letter), &items, at, true) {
                            d.letter = all[i];
                        }
                    }),
                    _ => {}
                }
                if !smb {
                    let hint = d.host.trim().to_string();
                    line(ui, tr("Name"), tr("What it's called in Daleris"), &mut |ui| _ = field(ui, &mut d.name, ui.available_width(), &hint, tr("Name")));
                }
                if !smb || cfg!(windows) {
                    let (label, tip) = if smb { (tr("Connect again at sign-in"), "") } else { (tr("Keep signed in"), tr("The password goes to the system's own store for passwords, once it has worked")) };
                    ui.allocate_ui_with_layout(vec2(ui.available_width(), 30.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add_space(label_w);
                        let r = ui.scope(|ui| toggle(ui, &mut d.keep, label)).response;
                        if !tip.is_empty() {
                            r.on_hover_text(tip);
                        }
                    });
                }
                // the same height whatever the kind needs, so the buttons stay where they are
                let rest = top + 7.0 * STEP - ui.cursor().top();
                ui.add_space(rest.max(0.0));
            });
            ui.add_space(10.0);
            let ready = d.ready() && d.busy.is_none();
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                cancel = ui.add(secondary_button(tr("Cancel"))).clicked();
                let label = if d.away { tr("Add anyway") } else if d.old.is_some() { tr("Save") } else if d.kind == SMB { tr("Connect") } else { tr("Add") };
                go = ui.add_enabled(ready, primary_button(label, ready)).clicked() || (ready && !d.away && ops::enter_says_yes(ui));
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    if d.busy.is_some() {
                        ui.add(egui::Spinner::new().size(16.0).color(ACCENT()));
                    } else if let Some(why) = &d.failed {
                        let w = ui.available_width() - 8.0;
                        ui.allocate_ui_with_layout(vec2(w, 34.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            let mut job = egui::text::LayoutJob::simple(why.clone(), FontId::proportional(12.5), WARN(), w);
                            job.wrap.max_rows = 2;
                            // laid out here: a label in a row would take all of it as one line, over the buttons
                            let lines = ui.fonts_mut(|f| f.layout_job(job));
                            ui.label(lines).on_hover_text(why);
                        });
                    } else if cfg!(windows) && d.kind == SMB {
                        classic = button(ui, None, tr("Windows's own…"), true).on_hover_text(tr("Windows's dialog for this, which can also look for servers on the network")).clicked();
                    }
                });
            });
        });
        // what went wrong was about what stood there before
        if says(&d) != before {
            (d.failed, d.away, d.word_wrong) = (None, false, false);
        }
        if classic || cancel || modal.should_close() {
            self.untry_place(&mut d);
        }
        if classic {
            #[cfg(windows)]
            self.aside("map-drive", shell::map_network_drive, |app, ()| app.refresh_drives());
            return;
        }
        if cancel || modal.should_close() {
            return;
        }
        if pick {
            self.aside("pick-key", shell::pick_file, |app, p| {
                if let (Some(d), Some(p)) = (&mut app.servers.adding, p) {
                    d.key = p.display().to_string();
                }
            });
        }
        if go {
            if d.away && let (Some(site), Some(at)) = (d.site(), d.at()) {
                return self.placed(*d, &site, &at);
            }
            self.try_place(&mut d);
            // the desktop takes it from here
            if d.busy == Some(0) {
                return;
            }
        }
        self.servers.adding = Some(d);
    }

    /// Goes to a folder on a server, or opens a file there, when only the server knows which it is.
    pub(super) fn visit_server(&mut self, p: PathBuf) {
        let at = p.clone();
        self.away(&p.clone(), "visit", move || remote::stat(&at).ok().map(|f| f.what), move |app, what| {
            if what.is_some() {
                app.remember_place(&remote::shown(&p));
            }
            app.acts.push(if what == Some(remote::What::File) { Act::Open(p) } else { Act::Navigate(Loc::Dir(p)) });
        });
    }

    // ---------------------------------------------------------------- what a person has to decide

    fn ask_about(&mut self, site: Site, what: Trouble, then: impl FnOnce(&mut App) + Send + 'static, no: impl FnOnce(&mut App) + Send + 'static) {
        let keep = remote::access(&site).keep;
        self.servers.asked = Some(ServerAsk { user: site.user.clone(), site, what, word: String::new(), keep, focus: true, then: Box::new(then), no: Box::new(no) });
    }

    /// A folder on a server didn't open: asks for what's in the way. True if there's something to ask.
    pub(super) fn ask_server(&mut self, dir: &Path) -> bool {
        let Some((site, _)) = remote::of(dir) else { return false };
        let Some(t) = remote::trouble(&site) else { return false };
        if self.servers.asked.is_none() && self.servers.adding.is_none() {
            self.ask_about(site, t, |app| app.acts.push(Act::Retry), |_| {});
        }
        true
    }

    pub(super) fn server_ask_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut a) = self.servers.asked.take() else { return };
        let (mut go, mut cancel, mut edit) = (false, false, false);
        let host = a.site.host.clone();
        let saved = self.settings.servers.iter().find(|p| remote::of(&p.at).is_some_and(|(s, _)| s == a.site)).map(|p| p.at.clone());
        let modal = egui::Modal::new(egui::Id::unique("server_ask")).frame(ops::dialog_frame(ctx)).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 80.0).min(460.0));
            ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0_f32, LINE());
            let title = |ui: &mut Ui, text: String| {
                ui.add(egui::Label::new(egui::RichText::new(text).size(16.0).strong()).wrap());
                ui.add_space(8.0);
            };
            // to be read out and compared, so it stands alone and can be copied
            let print = |ui: &mut Ui, text: &str| {
                ui.add_space(10.0);
                egui::Frame::new().fill(BG()).stroke(Stroke::new(1.0_f32, LINE())).corner_radius(by_look(6, 8)).inner_margin(egui::Margin::symmetric(10, 8)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(egui::Label::new(egui::RichText::new(text).monospace().size(12.5)).wrap().selectable(true));
                });
            };
            let mut yes = None;
            match &a.what {
                Trouble::SignIn { wrong } | Trouble::KeyLocked { wrong } => {
                    let key = matches!(a.what, Trouble::KeyLocked { .. });
                    title(ui, if key { trf!("Password for the key file of {host}", host = host) } else { trf!("Sign in to {host}", host = host) });
                    let label_w = [tr("User name"), tr("Password")].iter().map(|l| text_w(ui, l, 13.5)).fold(0.0, f32::max) + 16.0;
                    let line = |ui: &mut Ui, label: &str, control: &mut dyn FnMut(&mut Ui)| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            let (r, _) = ui.allocate_exact_size(vec2(label_w - 8.0, by_look(30.0, 32.0)), Sense::hover());
                            ui.painter().text(r.left_center(), Align2::LEFT_CENTER, label, FontId::proportional(13.5), TEXT());
                            control(ui);
                        });
                        ui.add_space(4.0);
                    };
                    let mut first = std::mem::take(&mut a.focus);
                    if !key {
                        line(ui, tr("User name"), &mut |ui| {
                            // another user is another sign-in, which for a saved place is changed there
                            let r = ui.add_enabled(saved.is_none(), egui::TextEdit::singleline(&mut a.user).desired_width(ui.available_width()).min_size(vec2(0.0, 30.0)).align(Align2::LEFT_CENTER));
                            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, tr("User name")));
                            if first && a.user.is_empty() && saved.is_none() {
                                r.request_focus();
                                first = false;
                            }
                        });
                    }
                    line(ui, tr("Password"), &mut |ui| {
                        let r = archives::password_field(ui, &mut a.word, false, ui.available_width() + 8.0);
                        if *wrong {
                            ui.painter().rect_stroke(r.rect, CornerRadius::same(R_ROW()), Stroke::new(1.0_f32, WARN()), StrokeKind::Inside);
                            r.clone().on_hover_text(a.what.to_string());
                        }
                        if first {
                            r.request_focus();
                        }
                    });
                    if saved.is_some() {
                        ui.horizontal(|ui| {
                            ui.add_space(label_w);
                            toggle(ui, &mut a.keep, tr("Keep signed in"));
                        });
                    }
                    yes = Some((tr("Sign in"), !a.word.is_empty()));
                }
                Trouble::NewHost { print: p, .. } => {
                    title(ui, trf!("Is this the right {host}?", host = host));
                    ui.label(tr("Daleris hasn't connected to this server before. Its key has this fingerprint, which whoever runs the server can confirm:"));
                    print(ui, p);
                    yes = Some((tr("Yes, connect"), true));
                }
                Trouble::OtherHost { print: p, file } => {
                    title(ui, trf!("{host} isn't the server it was", host = host));
                    ui.label(tr("It shows another key than the one that's known. Either it was set up anew, or somebody is pretending to be it. Daleris doesn't connect, and nothing was sent."));
                    print(ui, p);
                    ui.add_space(10.0);
                    ui.label(egui::RichText::new(trf!("If whoever runs the server confirms the new key, take the line for {host} out of {file}.", host = host, file = file.display())).color(DIM()));
                }
                Trouble::Revoked { print: p, file } => {
                    title(ui, trf!("The key of {host} has been withdrawn", host = host));
                    ui.label(trf!("{file} says that nobody may trust this key any more. Daleris doesn't connect, and nothing was sent.", file = file.display()));
                    print(ui, p);
                }
                Trouble::HostList { .. } => {
                    title(ui, trf!("Can't be sure of {host}", host = host));
                    ui.label(a.what.to_string());
                }
                Trouble::Certificate { print: p, other: true, .. } => {
                    title(ui, trf!("{host} isn't the server it was", host = host));
                    ui.label(tr("It shows another certificate than the one that was accepted. Either it was set up anew, or somebody is pretending to be it. Daleris doesn't connect, and nothing was sent."));
                    print(ui, p);
                    ui.add_space(10.0);
                    let how = if saved.is_some() { tr("If whoever runs the server confirms the new certificate, remove its places in Daleris and add them again.") } else { tr("If whoever runs the server confirms the new certificate, close Daleris and connect again.") };
                    ui.label(egui::RichText::new(how).color(DIM()));
                }
                Trouble::Certificate { print: p, why, other: false } => {
                    title(ui, trf!("The certificate of {host} isn't trusted", host = host));
                    ui.label(trf!("What's wrong with it: {error}. That's usual for a server of your own. For any other, somebody may be reading along.", error = why));
                    ui.add_space(6.0);
                    ui.label(tr("Its fingerprint (SHA-256):"));
                    print(ui, p);
                    yes = Some((tr("Trust this one"), true));
                }
                Trouble::NoTls => {
                    title(ui, trf!("{host} offers no encryption", host = host));
                    ui.label(tr("Without it, everyone on the way can read the password and the files. Daleris only connects like that when the place is set to Unencrypted."));
                }
                Trouble::KeyFile(_) => {
                    title(ui, trf!("Can't sign in to {host}", host = host));
                    ui.label(a.what.to_string());
                }
            }
            ui.add_space(16.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                cancel = ui.add(secondary_button(if yes.is_some() { tr("Cancel") } else { tr("Close") })).clicked();
                if let Some((label, ready)) = yes {
                    // Enter says yes to a password, never to a server nobody has looked at
                    let enter = matches!(a.what, Trouble::SignIn { .. } | Trouble::KeyLocked { .. }) && ops::enter_says_yes(ui);
                    go = ui.add_enabled(ready, primary_button(label, ready)).clicked() || (ready && enter);
                }
                if saved.is_some() && matches!(a.what, Trouble::SignIn { .. } | Trouble::KeyLocked { .. } | Trouble::KeyFile(_) | Trouble::NoTls) {
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| edit = button(ui, None, tr("Change place…"), true).clicked());
                }
            });
        });
        if edit {
            (a.no)(self);
            return self.edit_place(&saved.unwrap_or_default());
        }
        if go {
            return self.server_answer(a, saved.is_some());
        }
        if cancel || modal.should_close() {
            return (a.no)(self);
        }
        self.servers.asked = Some(a);
    }

    fn server_answer(&mut self, a: ServerAsk, saved: bool) {
        let site = a.site.clone();
        match &a.what {
            Trouble::NewHost { line, .. } => {
                if let Err(e) = remote::hosts::learn(line) {
                    self.toast(trf!("Couldn't keep the server's key: {error}", error = e), true);
                    return;
                }
                remote::again(&site);
            }
            Trouble::Certificate { print, .. } => {
                remote::set_access(&site, Access { pin: Some(print.clone()), ..remote::access(&site) });
                if saved {
                    let print = print.clone();
                    let s = site.clone();
                    self.change_places(move |all| all.iter_mut().filter(|p| remote::of(&p.at).is_some_and(|(x, _)| x == s)).for_each(|p| p.pin = Some(print.clone())));
                }
            }
            _ => {
                let keep = a.keep && saved;
                let user = a.user.trim().to_string();
                let new = Site { user, ..site.clone() };
                // the places first, as they say what's kept from then on
                if saved && keep_as_chosen(&mut self.settings.servers.clone(), &site, keep) {
                    let s = site.clone();
                    self.change_places(move |all| _ = keep_as_chosen(all, &s, keep));
                }
                remote::set_access(&new, Access { word: Some(a.word.clone()), keep, stored: false, good: false, ..remote::access(&site) });
                if new != site {
                    // the same folder as somebody else
                    let at = self.tabs.get(self.active).and_then(|t| remote::of(t.dir()?)).filter(|(s, _)| *s == site).map_or_else(|| "/".into(), |(_, at)| at);
                    self.acts.push(Act::Navigate(Loc::Dir(new.path(&at))));
                    return;
                }
            }
        }
        (a.then)(self);
    }

    // ---------------------------------------------------------------- opening, and putting back

    /// Gives `then` a file on a server as one on this PC. What's saved in that goes back, if the person says so.
    pub(super) fn with_file_from(&mut self, at: PathBuf, then: impl FnOnce(&mut App, PathBuf) + Send + 'static) {
        let q = at.clone();
        self.away(&at.clone(), "from-server", move || opened::begin(&q), move |app, o| match o {
            Ok(o) => {
                let dir = o.copy.parent().map(Path::to_path_buf);
                // like any other copy: with its progress, once it takes a while
                if let Some(id) = app.start_job(crate::fileops::Kind::Copy, vec![at], dir) {
                    app.servers.opening.push((id, o, Box::new(then)));
                }
            }
            Err(e) => app.toast(trf!("Couldn't open {name}: {error}", name = remote::title(&at), error = e), true),
        });
    }

    /// A copy job is over: true if it was for a file to open.
    pub(super) fn file_came(&mut self, id: u64) -> bool {
        let Some(i) = self.servers.opening.iter().position(|o| o.0 == id) else { return false };
        let (_, o, then) = self.servers.opening.remove(i);
        let copy = o.copy.clone();
        // stopped, or failed and said so
        self.aside("opened", move || opened::watch(o), move |app, there| {
            if there {
                then(app, copy);
            }
        });
        true
    }

    /// Looks now and then whether a program saved one of the copies.
    pub(super) fn look_for_saved(&mut self) {
        if self.picker.is_some() || waits_for_win_e() {
            return;
        }
        match self.servers.looking {
            None => {
                self.servers.looking = Some(Instant::now());
                if self.writes_settings() {
                    bg::spawn("adopt", opened::adopt);
                }
                let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
                bg::spawn("saved-copies", move || {
                    loop {
                        std::thread::sleep(Duration::from_millis(1200));
                        if !opened::any() {
                            continue;
                        }
                        for it in opened::saved() {
                            let (theirs, gone) = match opened::theirs(&it) {
                                Ok(opened::Theirs::Changed(f)) => (Some(f), false),
                                Ok(opened::Theirs::Gone) => (None, true),
                                // when nobody can say, putting it back finds out
                                _ => (None, false),
                            };
                            let ask = Msg::Then(Box::new(move |app: &mut App| {
                                app.servers.back.retain(|b| b.it.copy != it.copy);
                                app.servers.back.push(PutBack { it, theirs, gone });
                            }));
                            if tx.send(ask).is_err() {
                                return;
                            }
                            ctx.request_repaint();
                        }
                    }
                });
            }
            Some(_) => {}
        }
    }

    pub(super) fn put_back_dialog(&mut self, ctx: &egui::Context) {
        if self.servers.back.is_empty() || self.servers.asked.is_some() || self.servers.adding.is_some() {
            return;
        }
        let b = self.servers.back.remove(0);
        let host = remote::of(&b.it.at).map(|(s, _)| s.host).unwrap_or_default();
        let (mut over, mut beside, mut no) = (false, false, false);
        let modal = egui::Modal::new(egui::Id::unique("put_back")).frame(ops::dialog_frame(ctx)).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 80.0).min(440.0));
            let title = if b.gone { trf!("\"{name}\" isn't on the server any more", name = b.it.name()) } else if b.theirs.is_some() { trf!("\"{name}\" was changed on both sides", name = b.it.name()) } else { trf!("Put \"{name}\" back?", name = b.it.name()) };
            ui.add(egui::Label::new(egui::RichText::new(title).size(16.0).strong()).wrap());
            ui.add_space(8.0);
            ui.label(match &b.theirs {
                Some(f) => trf!("You saved it here, and somebody changed it on {host} since you opened it ({time}). Replacing it there loses what they did.", host = host, time = fmt_filetime(f.mtime)),
                None if b.gone => trf!("You opened it from {host} and saved it since, and there it was deleted or moved away meanwhile. What you have is only on this PC.", host = host),
                None => trf!("You opened it from {host} and saved it since. What you changed is only on this PC so far.", host = host),
            });
            ui.add_space(16.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                no = ui.add(secondary_button(tr("Not now"))).on_hover_text(trf!("The copy stays on this PC: {path}", path = b.it.copy.display())).clicked();
                if b.theirs.is_some() {
                    beside = ui.add(primary_button(tr("Keep both"), true)).on_hover_text(tr("Yours gets a name of its own beside it")).clicked();
                    over = ui.add(secondary_button(tr("Replace it"))).clicked();
                } else {
                    over = ui.add(primary_button(if b.gone { tr("Put it there again") } else { tr("Put back") }, true)).clicked() || ops::enter_says_yes(ui);
                }
            });
        });
        if over || beside {
            let how = match &b.theirs {
                _ if beside => opened::How::Beside,
                _ if b.gone => opened::How::Again,
                f => opened::How::Over(f.clone().unwrap_or_else(|| b.it.there.clone())),
            };
            let name = b.it.name();
            self.toast(trf!("Putting {name} back…", name = name), false);
            let it = b.it.clone();
            let busy = self.activity.begins(I_COPY, trf!("Putting {name} back…", name = name));
            self.away(&b.it.at.clone(), "put-back", move || (opened::put_back(&it, &how), opened::theirs(&it)), move |app, (r, theirs)| {
                app.activity.ends(busy, r.is_ok());
                match &r {
                    Ok(_) => app.went(None, I_COPY, trf!("{name} is back on the server", name = name), None),
                    Err(e) => app.went_wrong(I_COPY, trf!("{name} wasn't put back", name = name), e.to_string(), None),
                }
                match r {
                    Ok(_) => {
                        app.toast(trf!("{name} is back on the server", name = name), false);
                        app.preview.path = None;
                        app.reload_servers();
                    }
                    // its folder can't be made again: asking the same once more leads nowhere
                    Err(e) if b.gone && e.kind() != std::io::ErrorKind::AlreadyExists => {
                        app.toast(trf!("Couldn't put {name} back: {error}. Yours is on this PC: {path}", name = name, error = e, path = b.it.copy.display()), true);
                    }
                    Err(e) => {
                        app.toast(trf!("Couldn't put {name} back: {error}", name = name, error = e), true);
                        // asked again, with what's true by now
                        let (theirs, gone) = match theirs {
                            Ok(opened::Theirs::Changed(f)) => (Some(f), false),
                            Ok(opened::Theirs::Gone) => (None, true),
                            Ok(opened::Theirs::Same) => (None, false),
                            Err(_) => (b.theirs, b.gone),
                        };
                        app.servers.back.push(PutBack { it: b.it, theirs, gone });
                    }
                }
            });
        } else if !no && !modal.should_close() {
            self.servers.back.insert(0, b);
        }
    }

    /// Nothing says when something changes on a server, so after doing something there its folders are read again.
    pub(super) fn reload_servers(&mut self) {
        for t in self.tabs.iter_mut().filter(|t| t.dir().is_some_and(fsx::is_remote)) {
            t.refresh_at = Some(Instant::now());
        }
    }

    /// Acts that need a folder other programs can see. True when `a` is one, which is then left be.
    pub(super) fn not_on_servers(&mut self, a: &Act, t: &Tab) -> bool {
        let far = t.dir().is_some_and(fsx::is_remote);
        let not = match a {
            Act::Terminal | Act::NativeMenu(_) | Act::KeepLocal(_) | Act::RunCustom(_) => far,
            Act::TerminalAt(p) | Act::RunAdmin(p) | Act::OpenTarget(p) | Act::Extract(p) => fsx::is_remote(p),
            Act::ExtractTo(p) | Act::Pack(p, _) | Act::PackAs(p) => p.iter().any(|p| fsx::is_remote(p)),
            _ => false,
        };
        if not {
            self.toast(tr("Only Daleris sees this server, other programs don't. Copy it to this PC first"), true);
        }
        not
    }

    /// The card of a place on This PC.
    pub(super) fn server_card(&mut self, ui: &mut Ui, p: &Server) {
        let (rect, resp) = ui.allocate_exact_size(vec2(290.0, 72.0), Sense::click());
        let drop = self.drop_zone(ui, &resp, &p.at);
        ui.painter().rect_filled(rect, CornerRadius::same(R_CARD()), if resp.hovered() || drop.is_some() { ROW_HOVER() } else { TILE() });
        if let Some(ok) = drop {
            list::drop_mark(ui.painter(), rect, R_CARD(), ok);
        }
        self.draw_icon(ui, Rect::from_center_size(rect.left_center() + vec2(30.0, 0.0), vec2(36.0, 36.0)), &p.at, "", true, 0);
        let x = rect.left() + 60.0;
        let g = truncated(ui, &p.name, FontId::proportional(14.0), TEXT(), rect.width() - 72.0);
        ui.painter().galley(pos2(x, rect.top() + 14.0), g, TEXT());
        let g = truncated(ui, &remote::shown(&p.at), FontId::proportional(12.0), DIM(), rect.width() - 72.0);
        ui.painter().galley(pos2(x, rect.top() + 40.0), g, DIM());
        focus_ring(ui, rect, R_CARD(), &resp);
        if resp.clicked() {
            self.acts.push(Act::Navigate(Loc::Dir(p.at.clone())));
        }
        if resp.middle_clicked() {
            self.acts.push(Act::NavigateNewTab(Loc::Dir(p.at.clone())));
        }
        let at = p.at.clone();
        glass::context_menu(&resp, |ui| {
            if self.open_apart_item(ui) {
                self.acts.push(Act::NavigateNewTab(Loc::Dir(at.clone())));
            }
            self.place_items(ui, &at);
        });
    }

    /// The right-click menu's part for a place, on This PC and in the sidebar.
    pub(super) fn place_items(&mut self, ui: &mut Ui, at: &Path) {
        if menu_item(ui, I_EDIT, tr("Change…"), "") {
            self.edit_place(at);
        }
        if menu_item(ui, I_CLOSE, tr("Remove"), "") {
            self.remove_place(at);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(host: &str, kind: usize) -> PlaceDialog {
        let mut d = PlaceDialog::new();
        d.choose(kind, 0);
        d.host = host.into();
        d.take_address();
        d
    }

    #[test]
    fn an_address_fills_in_the_dialog() {
        let d = with("sftp://me@Host.example:2222/home/a%20b", SMB);
        assert_eq!((d.kind, d.host.as_str(), d.port.as_str(), d.user.as_str(), d.folder.as_str()), (SFTP, "host.example", "2222", "me", "/home/a b"));
        assert_eq!(d.site().unwrap().path(&d.at().unwrap()), PathBuf::from("sftp://me@host.example:2222/home/a b"));
        let d = with("https://cloud.example/", FTP);
        assert_eq!((d.kind, d.lock, d.port.as_str(), d.ready()), (DAV, 0, "443", true));
        let d = with(r"\\nas\Bilder\", SFTP);
        assert_eq!((d.kind, d.host.as_str(), d.folder.as_str(), d.ready()), (SMB, "nas", "Bilder", true));
        // without a scheme it's the kind that's chosen
        let d = with("me@host/www", FTP);
        assert_eq!((d.kind, d.lock, d.host.as_str(), d.user.as_str(), d.folder.as_str(), d.port.as_str()), (FTP, 0, "host", "me", "/www", "21"));
        assert_eq!(with("fe80::1", SFTP).site().unwrap().address(), "sftp://[fe80::1]");
    }

    #[test]
    fn whether_a_password_is_kept_is_the_persons_choice() {
        let p = |at: &str, keep| Server { name: at.into(), at: at.into(), key: None, pin: None, keep };
        let mut all = [p("sftp://me@h/a", true), p("sftp://me@h/b", true), p("sftp://you@h/a", true)];
        let site = remote::of(&all[0].at).unwrap().0;
        assert!(!keep_as_chosen(&mut all, &site, true), "as it was");
        assert!(keep_as_chosen(&mut all, &site, false));
        assert_eq!(all.each_ref().map(|p| p.keep), [false, false, true]);
        assert!(keep_as_chosen(&mut all, &site, true));
        all.iter_mut().for_each(|p| p.pin = Some("AA".into()));
        forget_pins(&mut all, &[site]);
        assert_eq!(all.each_ref().map(|p| p.pin.is_some()), [false, false, true]);
    }

    #[test]
    fn the_usual_port_follows_the_choice_and_an_own_one_stays() {
        let mut d = with("host", FTP);
        d.choose(FTP, 1);
        assert_eq!(d.port, "990");
        d.port = "2121".into();
        d.choose(FTP, 2);
        assert_eq!((d.port.as_str(), d.scheme()), ("2121", Some(Scheme::FtpPlain)));
        d.port = "70000".into();
        assert!(!d.ready());
        d.port.clear();
        assert!(d.ready());
    }
}
