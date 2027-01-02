//! Downloads from the browser, and the repositories on its pages. The extension in `extension/` hands over what it would
//! have downloaded, or asks about a repository: the browser starts this program for that (native messaging), sends one
//! message and waits for one answer. That process shows no window.
//!
//! Which programs a browser may start so, and for which extensions, it reads from a small file per person: `connect`
//! writes it and takes it away again.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use crate::download::{self, Go, Want};
use crate::git::{self, Address, Kind};
use crate::i18n::tr;
use crate::links::{self, Offer};

/// What browsers know this program by. Not ours to change: the extension asks for it.
const HOST: &str = "io.github.mydrift_user.daleris";
/// The extension's ids: the first follows from the `key` in its manifest, the second is the Chrome Web Store's.
const CHROMIUM_IDS: [&str; 2] = ["nbehidcijmidagedahghmpliohfdcloe", "dngbiojehmgjloocdnkgkanajmhcjhgp"];
const FIREFOX_ID: &str = "daleris@mydrift.dev";

/// All cookies, the address and the rest fit in this many times over.
const MAX_MESSAGE: usize = 256 * 1024;

// ---------------------------------------------------------------- what the browser starts

/// Whether a browser started this. They choose the arguments: Chromium's give the extension's address, Firefox the path
/// of our file and the extension's id.
pub fn started_by_one() -> bool {
    let args: Vec<String> = std::env::args_os().skip(1).take(2).map(|a| a.to_string_lossy().into_owned()).collect();
    is_browsers(&args)
}

fn is_browsers(args: &[String]) -> bool {
    match args {
        [origin, ..] if origin.starts_with("chrome-extension://") => true,
        [file, id] => id == FIREFOX_ID && file.ends_with(&format!("{HOST}.json")),
        _ => false,
    }
}

/// Takes the one message and answers it. The exit code.
pub fn serve() -> i32 {
    // Rust passes bytes on as they are, also on Windows, where C would turn line ends into two bytes
    let started = std::cell::RefCell::new(None);
    let put = |w: &Want| {
        if w.go == Go::Run {
            *started.borrow_mut() = Some(w.id.clone());
        }
        download::put(w).map_err(|e| {
            log::error!("a download from the browser couldn't be started: {e}");
            // it may be written down all the same, and the browser goes on with it now
            let _ = download::put(&Want { go: Go::Remove, ..w.clone() });
            "write"
        })
    };
    let done = read_message(&mut std::io::stdin().lock()).and_then(|fields| {
        if fields.iter().any(|f| f.0 == "git") {
            return asked_git(fields).and_then(do_git);
        }
        answer(fields, put).map(|id| format!("\"id\":{}", quoted(&id)))
    });
    let text = match &done {
        Ok(more) => format!("{{\"ok\":true{}{more}}}", if more.is_empty() { "" } else { "," }),
        Err(why) => format!("{{\"ok\":false,\"reason\":{}}}", quoted(why)),
    };
    let started = started.into_inner();
    // never what was in it: addresses and cookies are the person's
    match &done {
        Ok(_) => log::info!("answered the browser"),
        Err(why) => log::warn!("refused what the browser sent: {why}"),
    }
    let mut out = std::io::stdout().lock();
    let sent = out.write_all(&(text.len() as u32).to_ne_bytes()).and_then(|()| out.write_all(text.as_bytes())).and_then(|()| out.flush());
    if let (Some(id), true) = (started, done.is_ok()) {
        crate::app::show_download(&id);
    }
    i32::from(done.is_err() || sent.is_err())
}

/// The id of the download a message was made into, empty for one that only asks if somebody's there; or why not, in a
/// word for the extension.
fn answer(fields: Vec<(String, Value)>, put: impl Fn(&Want) -> Result<(), &'static str>) -> Result<String, &'static str> {
    if fields.iter().any(|(k, v)| k == "hello" && *v == Value::Bool(true)) {
        return Ok(String::new());
    }
    let w = want_of(fields)?;
    put(&w)?;
    Ok(w.id)
}

/// One message: its length in four bytes, then that much JSON.
fn read_message(from: &mut impl Read) -> Result<Vec<(String, Value)>, &'static str> {
    let mut len = [0; 4];
    from.read_exact(&mut len).map_err(|_| "cut-off")?;
    let len = u32::from_ne_bytes(len) as usize;
    if len > MAX_MESSAGE {
        return Err("too-long");
    }
    let mut text = vec![0; len];
    from.read_exact(&mut text).map_err(|_| "cut-off")?;
    std::str::from_utf8(&text).ok().and_then(read_object).ok_or("not-understood")
}

/// The download a message asks for, if everything in it is what it should be. The extension only passes on what a
/// website made up, so none of it is believed.
fn want_of(fields: Vec<(String, Value)>) -> Result<Want, &'static str> {
    let mut w = Want::default();
    for (key, value) in fields {
        // how long it may be, which is far more than servers take
        let (to, max) = match key.as_str() {
            "url" => (&mut w.url, 16 * 1024),
            "referrer" => (&mut w.referrer, 16 * 1024),
            "cookies" => (&mut w.cookies, 64 * 1024),
            "agent" => (&mut w.agent, 1024),
            "name" => (&mut w.name, 1024),
            // the browser had it before it could be stopped, so the one from before goes again
            "drop" => {
                w.go = Go::Remove;
                (&mut w.id, 64)
            }
            "private" => {
                let Value::Bool(b) = value else { return Err("not-understood") };
                w.private = b;
                continue;
            }
            _ => continue,
        };
        let Value::Text(text) = value else { return Err("not-understood") };
        // a line end in a cookie would be a header of its own
        if text.len() > max || text.chars().any(char::is_control) {
            return Err(if key == "url" { "address" } else { "not-allowed" });
        }
        *to = text;
    }
    if !download::is_web(&w.url) {
        return Err("address");
    }
    if !w.referrer.is_empty() && !download::is_web(&w.referrer) {
        w.referrer.clear();
    }
    // Chromium's word for a name it can't make out or can't write here; the server or the address may know better
    if w.name == "download" {
        w.name.clear();
    }
    // a name, never a way to another folder; the browser has already taken out what its system doesn't allow
    if w.name.contains(['/', '\\']) || cfg!(windows) && w.name.contains([':', '*', '?', '"', '<', '>', '|']) || w.name == "." || w.name == ".." {
        return Err("name");
    }
    if w.go != Go::Remove {
        w.id = download::new_id();
    }
    Ok(w)
}

// ---------------------------------------------------------------- repositories

/// What a message about Git asks for, once everything in it is what it should be.
#[derive(Debug, PartialEq)]
enum AskedGit {
    Hosts,
    Find(Address),
    Clone(Address),
    /// the branch the page was about, and the item in it
    Open(Address, String, String),
    Server(String, Kind),
}

fn asked_git(fields: Vec<(String, Value)>) -> Result<AskedGit, &'static str> {
    let text = |name: &str| match fields.iter().find(|f| f.0 == name).map(|f| &f.1) {
        None => Ok(""),
        Some(Value::Text(t)) => Ok(t.as_str()),
        Some(_) => Err("not-understood"),
    };
    let url = text("url")?;
    let repository = || {
        // a name before the server is for one's own terminal, and could be a token
        let bare = url.split_once("://").is_none_or(|(way, rest)| !way.eq_ignore_ascii_case("https") || !rest.split('/').next().unwrap_or_default().contains('@'));
        Address::read(url).ok().filter(|_| bare).ok_or("address")
    };
    match text("git")? {
        "hosts" => Ok(AskedGit::Hosts),
        "find" => repository().map(AskedGit::Find),
        "clone" => repository().map(AskedGit::Clone),
        "open" => {
            let (branch, path) = (text("ref")?, text("path")?);
            if [branch, path].iter().any(|t| t.len() > 4096 || t.chars().any(char::is_control)) {
                return Err("address");
            }
            Ok(AskedGit::Open(repository()?, branch.to_string(), path.to_string()))
        }
        "server" => {
            let host = url.strip_prefix("https://").filter(|_| url.len() <= 2048).and_then(|r| r.split('/').next()).unwrap_or_default().to_ascii_lowercase();
            let host = host.strip_suffix(":443").unwrap_or(&host);
            let good = !host.is_empty() && !host.starts_with(['-', '.']) && host.chars().all(|c| c.is_alphanumeric() || ".-_:[]".contains(c));
            let kind = Kind::from_word(text("kind")?).ok_or("not-understood")?;
            if good { Ok(AskedGit::Server(host.to_string(), kind)) } else { Err("address") }
        }
        _ => Err("not-understood"),
    }
}

/// Does it, or has a window do it. What there is to say beside that it's done, as in the answer.
fn do_git(what: AskedGit) -> Result<String, &'static str> {
    let (program, servers, projects) = crate::app::git_for_browser().ok_or("off")?;
    let find = |a: &Address| {
        let (key, at) = (a.key.clone(), projects.clone());
        crate::bg::within(&projects, std::time::Duration::from_secs(4), move || git::find(&key, &at)).flatten()
    };
    let give = |o: Offer| {
        links::deliver(o).map(|()| String::new()).map_err(|e| {
            log::error!("no window for what the browser sent: {e}");
            "write"
        })
    };
    match what {
        AskedGit::Hosts => {
            let all: Vec<String> = servers.iter().map(|(h, k)| format!("{h}={}", k.word())).collect();
            Ok(format!("\"hosts\":{}", quoted(&all.join(" "))))
        }
        // not where: the page's script has no business with that
        AskedGit::Find(a) => Ok(format!("\"have\":{},\"name\":{}", find(&a).is_some(), quoted(&a.name))),
        AskedGit::Clone(a) => give(Offer::Clone(a.url)),
        AskedGit::Open(a, branch, path) => {
            let top = find(&a).ok_or("not-here")?;
            let (at, gone) = if path.is_empty() { (top, None) } else { program.of_page(&top, &branch, &path) };
            give(Offer::Show(at, gone))
        }
        AskedGit::Server(..) if crate::policy::is_fixed("git_servers") => Err("not-allowed"),
        AskedGit::Server(host, kind) => {
            // a window that's there has the settings in hand
            if !links::hand_over(&[Offer::Server(host.clone(), kind.word().to_string())]) {
                crate::app::add_git_server(&host, kind.word());
            }
            Ok(String::new())
        }
    }
}

// ---------------------------------------------------------------- as much JSON as that takes

#[derive(Debug, PartialEq)]
enum Value {
    Text(String),
    Bool(bool),
    /// a number or null, which nothing here is
    Other,
}

/// An object of texts, numbers, true, false and null. None for anything else, also for lists and objects inside it.
fn read_object(s: &str) -> Option<Vec<(String, Value)>> {
    let mut r = Reader(s);
    let mut out = Vec::new();
    r.eat('{')?;
    if r.eat('}').is_none() {
        loop {
            let key = r.text()?;
            r.eat(':')?;
            out.push((key, r.value()?));
            if r.eat(',').is_none() {
                break;
            }
        }
        r.eat('}')?;
    }
    r.space();
    r.0.is_empty().then_some(out)
}

struct Reader<'a>(&'a str);

impl Reader<'_> {
    fn space(&mut self) {
        self.0 = self.0.trim_start_matches([' ', '\t', '\r', '\n']);
    }

    fn eat(&mut self, c: char) -> Option<()> {
        self.space();
        self.0 = self.0.strip_prefix(c)?;
        Some(())
    }

    fn value(&mut self) -> Option<Value> {
        self.space();
        if self.0.starts_with('"') {
            return self.text().map(Value::Text);
        }
        let end = self.0.find(|c: char| !(c.is_ascii_alphanumeric() || "+-.".contains(c))).unwrap_or(self.0.len());
        let (word, rest) = self.0.split_at(end);
        self.0 = rest;
        match word {
            "true" => Some(Value::Bool(true)),
            "false" => Some(Value::Bool(false)),
            "null" => Some(Value::Other),
            n => n.starts_with(|c: char| c == '-' || c.is_ascii_digit()).then(|| n.parse::<f64>().ok()).flatten().map(|_| Value::Other),
        }
    }

    fn text(&mut self) -> Option<String> {
        self.eat('"')?;
        let mut out = String::new();
        loop {
            let c = self.next()?;
            match c {
                '"' => return Some(out),
                '\\' => match self.next()? {
                    c @ ('"' | '\\' | '/') => out.push(c),
                    'b' => out.push('\u{8}'),
                    'f' => out.push('\u{c}'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    'u' => {
                        let mut units = vec![self.hex()?];
                        // the first half of a character outside the first 65,536 is nothing without its second
                        if (0xD800..0xDC00).contains(&units[0]) {
                            self.0 = self.0.strip_prefix("\\u")?;
                            units.push(self.hex()?);
                        }
                        out.push_str(&String::from_utf16(&units).ok()?);
                    }
                    _ => return None,
                },
                c if c < ' ' => return None,
                c => out.push(c),
            }
        }
    }

    fn next(&mut self) -> Option<char> {
        let c = self.0.chars().next()?;
        self.0 = &self.0[c.len_utf8()..];
        Some(c)
    }

    fn hex(&mut self) -> Option<u16> {
        let digits = self.0.get(..4).filter(|d| d.bytes().all(|b| b.is_ascii_hexdigit()))?;
        self.0 = &self.0[4..];
        u16::from_str_radix(digits, 16).ok()
    }
}

fn quoted(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out + "\""
}

// ---------------------------------------------------------------- telling the browsers about this program

struct Browser {
    name: &'static str,
    /// there once it has been started
    profile: Option<PathBuf>,
    firefox: bool,
    /// the file it reads
    #[cfg(not(windows))]
    file: PathBuf,
    /// the registry keys it may look in for where the file is
    #[cfg(windows)]
    keys: &'static [&'static str],
}

#[cfg(windows)]
fn known() -> Vec<Browser> {
    const CHROME: &str = r"Software\Google\Chrome\NativeMessagingHosts";
    const CHROMIUM: &str = r"Software\Chromium\NativeMessagingHosts";
    let dir = |var: &str, p: &str| std::env::var_os(var).map(|d| PathBuf::from(d).join(p));
    let b = |name, profile: &str, keys| Browser { name, profile: dir("LOCALAPPDATA", profile), firefox: false, keys }; // i18n-ignore: a variable's name
    vec![
        b("Chrome", r"Google\Chrome\User Data", &[CHROME]), // i18n-ignore: a browser's name
        b("Edge", r"Microsoft\Edge\User Data", &[r"Software\Microsoft\Edge\NativeMessagingHosts"]), // i18n-ignore: a browser's name
        // built from Chromium, whose code only knows its own key and Chrome's
        b("Brave", r"BraveSoftware\Brave-Browser\User Data", &[r"Software\BraveSoftware\Brave-Browser\NativeMessagingHosts", CHROMIUM, CHROME]), // i18n-ignore: a browser's name
        b("Brave Origin", r"BraveSoftware\Brave-Origin\User Data", &[r"Software\BraveSoftware\Brave-Origin\NativeMessagingHosts", CHROMIUM, CHROME]), // i18n-ignore: a browser's name
        b("Chromium", r"Chromium\User Data", &[CHROMIUM]), // i18n-ignore: a browser's name
        b("Vivaldi", r"Vivaldi\User Data", &[r"Software\Vivaldi\NativeMessagingHosts", CHROMIUM, CHROME]), // i18n-ignore: a browser's name
        Browser { name: "Firefox", profile: dir("APPDATA", r"Mozilla\Firefox"), firefox: true, keys: &[r"Software\Mozilla\NativeMessagingHosts"] }, // i18n-ignore: a browser's name
    ]
}

#[cfg(not(windows))]
fn known() -> Vec<Browser> {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from).filter(|h| h.is_absolute()) else { return Vec::new() };
    let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|d| d.is_absolute()).unwrap_or_else(|| home.join(".config"));
    known_in(&home, &config)
}

#[cfg(not(windows))]
fn known_in(home: &Path, config: &Path) -> Vec<Browser> {
    let mac = cfg!(target_os = "macos");
    let base = if mac { home.join("Library/Application Support") } else { config.to_path_buf() }; // i18n-ignore: folder name
    let b = |name, on_linux: &str, on_mac: &str| {
        let profile = base.join(if mac { on_mac } else { on_linux });
        Browser { name, firefox: false, file: profile.join("NativeMessagingHosts").join(format!("{HOST}.json")), profile: Some(profile) }
    };
    let mut all = vec![
        b("Chrome", "google-chrome", "Google/Chrome"), // i18n-ignore: a browser's name
        b("Edge", "microsoft-edge", "Microsoft Edge"), // i18n-ignore: a browser's name
        b("Brave", "BraveSoftware/Brave-Browser", "BraveSoftware/Brave-Browser"), // i18n-ignore: a browser's name
        b("Brave Origin", "BraveSoftware/Brave-Origin", "BraveSoftware/Brave-Origin"), // i18n-ignore: a browser's name
        b("Chromium", "chromium", "Chromium"), // i18n-ignore: a browser's name
        b("Vivaldi", "vivaldi", "Vivaldi"), // i18n-ignore: a browser's name
    ];
    // it still reads this from ~/.mozilla where its profile is in ~/.config, as new ones are on Linux
    let (profiles, hosts) = if mac { ([base.join("Firefox"), base.join("Firefox")], base.join("Mozilla/NativeMessagingHosts")) } else { ([home.join(".mozilla/firefox"), base.join("mozilla/firefox")], home.join(".mozilla/native-messaging-hosts")) }; // i18n-ignore: folder names
    all.push(Browser { name: "Firefox", profile: profiles.into_iter().find(|p| p.is_dir()), firefox: true, file: hosts.join(format!("{HOST}.json")) }); // i18n-ignore: a browser's name
    all
}

/// What the file says: this program, for our extension and no other.
fn manifest(firefox: bool, program: &str) -> String {
    let allowed = if firefox {
        format!("\"allowed_extensions\": [{}]", quoted(FIREFOX_ID))
    } else {
        let all: Vec<String> = CHROMIUM_IDS.iter().map(|id| quoted(&format!("chrome-extension://{id}/"))).collect();
        format!("\"allowed_origins\": [{}]", all.join(", "))
    };
    format!("{{\n  \"name\": {},\n  \"description\": \"Daleris\",\n  \"path\": {},\n  \"type\": \"stdio\",\n  {allowed}\n}}\n", quoted(HOST), quoted(program)) // i18n-ignore: a file for browsers
}

/// Where this program is for somebody who starts it later.
pub(crate) fn program() -> Option<String> {
    crate::update::program()?.to_str().map(String::from)
}

impl Browser {
    fn installed(&self) -> bool {
        self.profile.as_ref().is_some_and(|p| p.is_dir())
    }

    /// What it reads now.
    #[cfg(not(windows))]
    fn now(&self) -> Option<String> {
        std::fs::read_to_string(&self.file).ok()
    }

    #[cfg(not(windows))]
    fn set(&self, text: &str) -> Result<(), String> {
        put_file(&self.file, text)
    }

    /// The browser's folder for these only goes with it if nothing else is in it.
    #[cfg(not(windows))]
    fn clear(&self) -> std::io::Result<()> {
        match std::fs::remove_file(&self.file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            Err(_) => Ok(()),
            Ok(()) => {
                let _ = self.file.parent().map(std::fs::remove_dir);
                Ok(())
            }
        }
    }

    /// The file that the browser's registry keys lead to: one for Firefox, one for all others.
    #[cfg(windows)]
    fn file(&self) -> Option<PathBuf> {
        let name = if self.firefox { "firefox" } else { "chromium" };
        // Firefox passes this path on, which is how `started_by_one` knows it
        std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join(daleris_integration::app::NAME).join("browser").join(name).join(format!("{HOST}.json"))) // i18n-ignore: folder names
    }

    #[cfg(windows)]
    fn now(&self) -> Option<String> {
        let (hive, file) = (daleris_integration::reg::Hive::real(), self.file()?);
        let leads = |k: &&str| hive.read_text(&format!(r"{k}\{HOST}"), "").as_deref() == file.to_str();
        self.keys.iter().all(leads).then(|| std::fs::read_to_string(&file).ok()).flatten()
    }

    #[cfg(windows)]
    fn set(&self, text: &str) -> Result<(), String> {
        let hive = daleris_integration::reg::Hive::real();
        let file = self.file().ok_or(tr("There's no folder for this person's programs"))?;
        put_file(&file, text)?;
        for k in self.keys {
            let key = format!(r"{k}\{HOST}");
            if !hive.write_text(&key, "", &file.display().to_string()) {
                return Err(trf!("Couldn't write {file}: {error}", file = key, error = std::io::Error::last_os_error()));
            }
        }
        Ok(())
    }

    #[cfg(windows)]
    fn clear(&self) -> std::io::Result<()> {
        let hive = daleris_integration::reg::Hive::real();
        for k in self.keys {
            hive.delete_tree(&format!(r"{k}\{HOST}"));
            hive.delete_if_empty(k);
        }
        if let Some(dir) = self.file().as_deref().and_then(Path::parent).and_then(Path::parent).filter(|d| d.exists()) {
            std::fs::remove_dir_all(dir)?;
        }
        Ok(())
    }
}

fn put_file(file: &Path, text: &str) -> Result<(), String> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| trf!("Couldn't create {folder}: {error}", folder = dir.display(), error = e))?;
    }
    std::fs::write(file, text).map_err(|e| trf!("Couldn't write {file}: {error}", file = file.display(), error = e))
}

/// Every browser this works with: its name, whether this person has it, and whether it would find this very program.
pub fn browsers() -> Vec<(&'static str, bool, bool)> {
    let program = program().unwrap_or_default();
    // some look in another's place, so a browser that isn't here can seem connected
    known().iter().map(|b| (b.name, b.installed(), b.installed() && b.now().is_some_and(|t| t == manifest(b.firefox, &program)))).collect()
}

/// Lets the extension reach this program in every browser this person has, or takes that away from all of them.
/// Touches the disk, so not for the window's own thread.
pub fn connect(on: bool) -> Result<(), String> {
    #[cfg(windows)]
    if on && crate::integration::is_elevated() {
        return Err(tr("Daleris is running as administrator, so these can't be changed here. Run it normally.").into());
    }
    connect_all(&known(), on)
}

fn connect_all(all: &[Browser], on: bool) -> Result<(), String> {
    if !on {
        // all of them, also after one that couldn't be
        return all.iter().map(|b| b.clear().map_err(|e| e.to_string())).fold(Ok(()), Result::and);
    }
    let program = program().ok_or(tr("bad path"))?;
    let here: Vec<&Browser> = all.iter().filter(|b| b.installed()).collect();
    if here.is_empty() {
        return Err(tr("None of the browsers this works with is here: Chrome, Edge, Brave, Chromium, Vivaldi and Firefox").into());
    }
    for b in here {
        let text = manifest(b.firefox, &program);
        if b.now().as_deref() != Some(text.as_str()) {
            b.set(&text)?;
        }
    }
    Ok(())
}

/// For every start: has the browsers find this program when the extension may reach it, also after it was moved and in a
/// browser installed since, or takes away what leads to it.
pub fn keep(on: bool) -> Result<(), String> {
    #[cfg(windows)]
    if crate::integration::is_elevated() {
        return Ok(());
    }
    keep_all(&known(), on)
}

fn keep_all(all: &[Browser], on: bool) -> Result<(), String> {
    if on {
        return if all.iter().any(Browser::installed) { connect_all(all, true) } else { Ok(()) };
    }
    // what leads to another Daleris isn't this one's to take away
    let program = program().ok_or(tr("bad path"))?;
    let ours: Vec<&Browser> = all.iter().filter(|b| b.now().is_some_and(|t| t == manifest(b.firefox, &program))).collect();
    ours.iter().map(|b| b.clear().map_err(|e| e.to_string())).fold(Ok(()), Result::and)
}

/// `--browsers on` or `off`, and how it stands. The exit code if this was that.
pub fn handle_command_line() -> Option<i32> {
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    match args.first().map(String::as_str) {
        // what the uninstallers run, see `handle_integration_command`, which does the rest
        Some("--restore-explorer") => {
            if let Err(e) = connect(false) {
                log::warn!("couldn't disconnect the browsers: {}", crate::logging::private(e));
            }
            None
        }
        Some("--browsers") => {
            let done = match args.get(1).map(String::as_str) {
                Some("on") => connect(true),
                Some("off") => connect(false),
                _ => Ok(()),
            };
            if let Some(on) = args.get(1).filter(|a| done.is_ok() && ["on", "off"].contains(&a.as_str())) {
                crate::app::set_browser_downloads(on == "on");
            }
            for (name, installed, connected) in browsers() {
                println!("{name}: installed={installed} connected={connected}");
            }
            if let Err(e) = &done {
                eprintln!("{e}");
            }
            Some(i32::from(done.is_err()))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn framed(json: &str) -> Vec<u8> {
        [&(json.len() as u32).to_ne_bytes()[..], json.as_bytes()].concat()
    }

    fn told(bytes: &[u8]) -> Result<Want, &'static str> {
        want_of(read_message(&mut &bytes[..])?)
    }

    #[test]
    fn a_message_becomes_a_download() {
        let w = told(&framed(r#" { "url" : "https://example.org/a?b=1", "referrer":"https://example.org/","cookies":"a=b; c=\"d\"","agent":"X\/1","name":"\u00dcber \ud83d\ude00 ä.zip","private":true,"size":-1.5e3,"more":null } "#)).unwrap();
        assert_eq!((w.url.as_str(), w.referrer.as_str(), w.cookies.as_str(), w.agent.as_str(), w.name.as_str(), w.private), ("https://example.org/a?b=1", "https://example.org/", "a=b; c=\"d\"", "X/1", "Über \u{1F600} ä.zip", true));
        assert!(!w.id.is_empty() && w.go == Go::Run);
        assert_eq!(told(&framed(r#"{"url":"https://a/b.zip","name":"download"}"#)).unwrap().name, "");
        let gone = told(&framed(r#"{"url":"https://a/b","drop":"12-3-0"}"#)).unwrap();
        assert_eq!((gone.id.as_str(), gone.go), ("12-3-0", Go::Remove));
    }

    #[test]
    fn only_whole_messages_of_a_sane_length_are_read() {
        let good = framed(r#"{"url":"https://a/b"}"#);
        assert!(told(&good).is_ok());
        for n in 0..good.len() {
            assert_eq!(told(&good[..n]), Err("cut-off"), "{n} bytes");
        }
        assert_eq!(told(&u32::MAX.to_ne_bytes()), Err("too-long"));
        assert_eq!(told(&framed(&format!("{{\"x\":\"{}\"}}", "a".repeat(MAX_MESSAGE)))), Err("too-long"));
        assert_eq!(told(&[&2u32.to_ne_bytes()[..], &[0xff, 0xfe]].concat()), Err("not-understood"), "no text");
    }

    #[test]
    fn anything_but_a_flat_object_is_refused() {
        for bad in ["", "null", "[]", "\"a\"", "{", "{}}", "{\"a\"}", "{\"a\":}", "{\"a\":1,}", "{\"a\":[1]}", "{\"a\":{}}", "{\"a\":yes}", "{\"a\":inf}", "{\"a\":\"b}", "{\"a\":\"\\x\"}", "{\"a\":\"\\u12\"}", "{\"a\":\"\\u+123\"}", "{\"a\":\"\\ud83d\"}", "{\"a\":\"\\ude00\"}", "{\"a\":\"\\ud83d\\u0041\"}", "{\"a\":\"\n\"}", "{'a':1}", "{\"a\":\"\\u00\u{e4}\"}"] {
            assert_eq!(read_object(bad), None, "{bad}");
        }
        assert_eq!(read_object("{}"), Some(vec![]));
    }

    #[test]
    fn what_a_website_made_up_is_refused() {
        for (bad, why) in [
            (r#"{}"#, "address"),
            (r#"{"url":"file:///etc/passwd"}"#, "address"),
            (r#"{"url":"https://a/\nb"}"#, "address"),
            (r#"{"url":7}"#, "not-understood"),
            (r#"{"url":"https://a/b","private":"yes"}"#, "not-understood"),
            (r#"{"url":"https://a/b","cookies":"a=b\r\nHost: c"}"#, "not-allowed"),
            (r#"{"url":"https://a/b","agent":"a\u0000"}"#, "not-allowed"),
            (r#"{"url":"https://a/b","name":"../../.bashrc"}"#, "name"),
            (r#"{"url":"https://a/b","name":"..\\x"}"#, "name"),
            (r#"{"url":"https://a/b","name":".."}"#, "name"),
        ] {
            assert_eq!(told(&framed(bad)), Err(why), "{bad}");
        }
        assert_eq!(told(&framed(&format!(r#"{{"url":"https://a/{}"}}"#, "b".repeat(20_000)))), Err("address"));
        assert_eq!(told(&framed(r#"{"url":"https://a/b","referrer":"about:blank"}"#)).unwrap().referrer, "", "not worth refusing it for");
    }

    #[test]
    fn asking_if_somebody_is_there_downloads_nothing() {
        let fields = |s: &str| read_object(s).unwrap();
        assert_eq!(answer(fields(r#"{"hello":true}"#), |_| panic!("nothing was asked for")), Ok(String::new()));
        assert_eq!(answer(fields(r#"{"url":"https://a/b"}"#), |_| Err("write")), Err("write"));
    }

    #[test]
    fn what_a_page_says_about_git_is_looked_at_again() {
        let asked = |s: &str| asked_git(read_object(s).unwrap());
        let a = Address::read("https://example.org/owner/repo").unwrap();
        assert_eq!(asked(r#"{"git":"hosts"}"#), Ok(AskedGit::Hosts));
        assert_eq!(asked(r#"{"git":"find","url":"https://example.org/owner/repo"}"#), Ok(AskedGit::Find(a.clone())));
        assert!(matches!(asked(r#"{"git":"clone","url":"git@example.org:owner/repo.git"}"#), Ok(AskedGit::Clone(b)) if b.key == a.key));
        assert_eq!(asked(r#"{"git":"open","url":"https://example.org/owner/repo","path":"src/main.rs","ref":"main"}"#), Ok(AskedGit::Open(a.clone(), "main".into(), "src/main.rs".into())));
        assert_eq!(asked(r#"{"git":"open","url":"https://example.org/owner/repo"}"#), Ok(AskedGit::Open(a, String::new(), String::new())));
        assert_eq!(asked(r#"{"git":"server","url":"https://Git.example.org:8443/","kind":"forgejo"}"#), Ok(AskedGit::Server("git.example.org:8443".into(), Kind::Forgejo)));
        for (bad, why) in [
            (r#"{"git":"clone","url":"http://example.org/a/b"}"#, "address"),
            (r#"{"git":"clone","url":"ext::sh"}"#, "address"),
            (r#"{"git":"clone","url":"https://me:secret@example.org/a/b"}"#, "address"),
            (r#"{"git":"clone","url":"https://token@example.org/a/b"}"#, "address"),
            (r#"{"git":"clone","url":"https://example.org/a/b\nc"}"#, "address"),
            (r#"{"git":"clone","url":"--upload-pack=x"}"#, "address"),
            (r#"{"git":"clone"}"#, "address"),
            (r#"{"git":"clone","url":true}"#, "not-understood"),
            (r#"{"git":true}"#, "not-understood"),
            (r#"{"git":"push","url":"https://example.org/a/b"}"#, "not-understood"),
            (r#"{"git":"open","url":"https://example.org/a/b","path":"a\u0000b"}"#, "address"),
            (r#"{"git":"server","url":"https://me@example.org/","kind":"gitlab"}"#, "address"),
            (r#"{"git":"server","url":"http://example.org/","kind":"gitlab"}"#, "address"),
            (r#"{"git":"server","url":"https://example.org|x/","kind":"gitlab"}"#, "address"),
            (r#"{"git":"server","url":"https://example.org/","kind":"x"}"#, "not-understood"),
        ] {
            assert_eq!(asked(bad), Err(why), "{bad}");
        }
    }

    #[test]
    fn a_browser_is_known_by_what_it_passes() {
        let is = |a: &[&str]| is_browsers(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert!(is(&["chrome-extension://nbehidcijmidagedahghmpliohfdcloe/"]));
        assert!(is(&["chrome-extension://nbehidcijmidagedahghmpliohfdcloe/", "--parent-window=0"]));
        assert!(is(&["/home/a/.mozilla/native-messaging-hosts/io.github.mydrift_user.daleris.json", FIREFOX_ID]));
        assert!(!is(&[]) && !is(&["/home/a"]) && !is(&["/home/a", "/home/b"]) && !is(&["/home/a", FIREFOX_ID]));
    }

    /// What the extension's own files say has to fit what's here, or no browser lets one reach the other.
    #[test]
    fn the_extension_and_the_program_know_each_other() {
        use sha2::{Digest, Sha256};
        let (chromium, firefox) = (include_str!("../extension/manifest.json"), include_str!("../extension/manifest.firefox.json"));
        let key = chromium.split("\"key\": \"").nth(1).and_then(|k| k.split('"').next()).unwrap();
        // base64, six bits a letter; a browser names an extension by the start of its key's hash, in the letters a to p
        let mut der = Vec::new();
        let (mut bits, mut have) = (0u32, 0);
        for c in key.bytes().filter(|c| *c != b'=') {
            let v = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/".iter().position(|l| *l == c).unwrap();
            bits = bits << 6 | v as u32;
            have += 6;
            if have >= 8 {
                have -= 8;
                der.push((bits >> have) as u8);
                bits &= (1 << have) - 1;
            }
        }
        let id: String = Sha256::digest(&der).iter().take(16).flat_map(|b| [b >> 4, b & 15]).map(|n| (b'a' + n) as char).collect();
        assert_eq!(id, CHROMIUM_IDS[0]);
        assert!(firefox.contains(&format!("\"id\": \"{FIREFOX_ID}\"")));
        assert!(include_str!("../extension/common.js").contains(&format!("\"{HOST}\"")));
        // two manifests, as Firefox wants its background script and its id said its own way, but the same extension
        for part in ["\"version\": ", "\"permissions\": ", "\"host_permissions\": ", "\"name\": ", "\"default_popup\": "] {
            let line = |s: &'static str| s.lines().find(|l| l.contains(part)).unwrap();
            assert_eq!(line(chromium), line(firefox));
        }
    }

    #[test]
    fn the_extension_says_the_same_in_every_language() {
        let names = |s: &'static str| s.lines().filter(|l| l.starts_with("  \"")).collect::<Vec<_>>();
        let en = names(include_str!("../extension/_locales/en/messages.json"));
        assert!(en.len() > 5);
        assert_eq!(en, names(include_str!("../extension/_locales/de/messages.json")));
        assert_eq!(en, names(include_str!("../extension/_locales/it/messages.json")));
    }

    #[test]
    fn the_file_for_browsers_allows_our_extension_only() {
        let c = manifest(false, "C:\\Users\\J\u{f6}rg \"x\"\\daleris.exe");
        assert!(c.contains(r#""path": "C:\\Users\\Jörg \"x\"\\daleris.exe""#), "{c}");
        assert!(c.contains(r#""allowed_origins": ["chrome-extension://nbehidcijmidagedahghmpliohfdcloe/", "chrome-extension://dngbiojehmgjloocdnkgkanajmhcjhgp/"]"#) && !c.contains("allowed_extensions"));
        let f = manifest(true, "/usr/bin/daleris");
        assert!(f.contains(r#""allowed_extensions": ["daleris@mydrift.dev"]"#) && !f.contains("allowed_origins"));
    }

    #[cfg(not(windows))]
    #[test]
    fn connecting_and_disconnecting_leaves_nothing_behind() {
        let home = std::env::temp_dir().join(format!("daleris-browser-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let all = || known_in(&home, &home.join(".config"));
        std::fs::create_dir_all(&home).unwrap();
        assert!(connect_all(&all(), true).is_err(), "no browser here");
        assert!(keep_all(&all(), true).is_ok(), "nobody asked for it");
        for b in all().iter().filter(|b| ["Chrome", "Brave"].contains(&b.name)) {
            std::fs::create_dir_all(b.profile.as_ref().unwrap()).unwrap();
        }
        let firefox = home.join(if cfg!(target_os = "macos") { "Library/Application Support/Firefox" } else { ".config/mozilla/firefox" });
        std::fs::create_dir_all(&firefox).unwrap();
        let there = || all().iter().filter(|b| b.file.is_file()).map(|b| b.name).collect::<Vec<_>>();

        connect_all(&all(), true).unwrap();
        assert_eq!(there(), ["Chrome", "Brave", "Firefox"], "those that are installed");
        let list = all();
        // a path from before an update is put right
        std::fs::write(&list[0].file, manifest(false, "/old/daleris")).unwrap();
        connect_all(&list, true).unwrap();
        assert_eq!(list[0].now(), Some(manifest(false, &program().unwrap())));
        // a start with the switch off takes away what leads here, but not what leads to another Daleris
        std::fs::write(&list[0].file, manifest(false, "/other/daleris")).unwrap();
        keep_all(&list, false).unwrap();
        assert_eq!(there(), ["Chrome"]);
        keep_all(&list, true).unwrap();
        assert_eq!(there(), ["Chrome", "Brave", "Firefox"]);
        // another program's file stays, and so does its folder
        let other = list[0].file.with_file_name("other.json");
        std::fs::write(&other, "{}").unwrap();
        connect_all(&list, false).unwrap();
        connect_all(&list, false).unwrap();
        assert!(there().is_empty() && other.is_file());
        assert!(!list[2].file.parent().unwrap().exists() && list[2].installed());
        let _ = std::fs::remove_dir_all(&home);
    }
}
