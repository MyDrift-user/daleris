//! Git that goes to a server, and git that changes what's checked out: clone, fetch, pull, push and switching branches.
//!
//! What keeps a repository from running anything (see `crate::git`) holds here too, with this on top:
//!
//! - An address is https or ssh, and git is told to use nothing else, wherever a server or a setting would lead it.
//! - A clone has no hooks, no submodules and no filters but Git LFS's own, and an old git makes none.
//! - Before git writes files, the names of all of them are looked at (`look_over`).
//! - Signing in is git's business, by the person's own settings, as in their terminal. What a repository's own settings
//!   say about it (`network`) only counts once the person has said yes to exactly that.
//! - Nothing waits for a password nobody can see, and what git says is shown without anything that could be one.

use super::*;
use crate::i18n::tr;

/// A fetch nobody asked for: a server that takes the connection and says nothing would hold it for good.
const UNSEEN: Duration = Duration::from_secs(300);
/// Nothing that changes the files is ended halfway but by this.
pub(super) const LONG: Duration = Duration::from_secs(3600);

// ---------------------------------------------------------------- is this git fit for it

/// The oldest that clones, which is the one Debian 12 has.
const OLDEST: (u32, u32) = (2, 39);

/// Whether what `git --version` says is that version or a newer one.
fn is_new_enough(said: &str) -> bool {
    let mut n = said.split_whitespace().find(|w| w.starts_with(|c: char| c.is_ascii_digit())).unwrap_or_default().split('.').map(|p| p.parse().unwrap_or(0));
    (n.next().unwrap_or(0), n.next().unwrap_or(0)) >= OLDEST
}

impl Git {
    /// The version, when it's too old to clone with. Asks the disk.
    pub(super) fn out_of_date(&self) -> Option<String> {
        let mut c = self.command(self.exe.parent().unwrap_or(&self.exe), None);
        c.arg("--version");
        let said = text(&output(c, None, QUICK, &AtomicBool::new(false)).unwrap_or_default());
        (!is_new_enough(&said)).then(|| said.trim().trim_start_matches("git version ").to_string()) // i18n-ignore: git's words
    }
}

// ---------------------------------------------------------------- the names in a commit, before any of it is written

/// The longest path that's taken, in bytes. Linux has room for 4096.
const LONGEST: usize = 4000;
/// For going through all of them.
const LOOK: Duration = Duration::from_secs(300);

/// Goes through what `ls-tree -r -t -z` writes. Says why when something in it must not get on a disk, or else which links
/// there are, each with its object and its path.
fn go_through(list: &[u8], windows: bool) -> Result<Vec<(String, String)>, String> {
    let mut links = Vec::new();
    for entry in list.split(|b| *b == 0).filter(|e| !e.is_empty()) {
        let at = entry.iter().position(|b| *b == b'\t').unwrap_or(0);
        let (about, path) = (&entry[..at], entry.get(at + 1..).unwrap_or_default());
        if path.len() > LONGEST {
            return Err(trf!("There's a path in it that's too long: {name}", name = shown(path)));
        }
        if path.split(|b| *b == b'/' || (windows && *b == b'\\')).any(|part| is_no_name(part, windows)) {
            return Err(trf!("There's a file in it with a name that can't be here: {name}", name = shown(path)));
        }
        if let Some(object) = about.strip_prefix(b"120000 blob ") {
            links.push((String::from_utf8_lossy(object).into_owned(), shown(path)));
        }
    }
    Ok(links)
}

/// Whether a part of a path leads somewhere else, or some file system takes it for git's own folder. Those are refused
/// everywhere, as a copy can move to another system.
fn is_no_name(part: &[u8], windows: bool) -> bool {
    // macOS doesn't see these
    let unseen = |c: &char| matches!(c, '\u{200c}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{206a}'..='\u{206f}' | '\u{feff}');
    let name: String = String::from_utf8_lossy(part).chars().filter(|c| !unseen(c)).collect();
    // and Windows neither what's after a colon nor dots and spaces at the end
    let name = name.split(':').next().unwrap_or_default().trim_end_matches(['.', ' ']);
    matches!(part, b"" | b"." | b"..") || (windows && name.is_empty()) || [".git", "git~1"].iter().any(|g| name.eq_ignore_ascii_case(g))
}

/// A path for a message, which has no room for all of a long one.
pub(super) fn shown(path: &[u8]) -> String {
    let s = clean(&String::from_utf8_lossy(path));
    match s.char_indices().nth(80) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s,
    }
}

/// The first of the links that leads to a server, by what `cat-file --batch` says of them. Windows signs in to one with
/// the person's account just for looking.
fn to_a_server(mut said: &[u8]) -> Option<usize> {
    let mut n = 0;
    while let Some(end) = said.iter().position(|b| *b == b'\n') {
        let size = String::from_utf8_lossy(&said[..end]).rsplit(' ').next().and_then(|s| s.parse::<usize>().ok());
        said = &said[end + 1..];
        // one that's missing has only that line
        if let Some(size) = size {
            if said.len() >= 2 && size >= 2 && said[..2].iter().all(|b| matches!(b, b'/' | b'\\')) {
                return Some(n);
            }
            said = said.get(size.saturating_add(1)..).unwrap_or_default();
        }
        n += 1;
    }
    None
}

impl Git {
    /// Looks at every path in a commit, and gives the commit's full id when they may all be written. Nothing is until then.
    pub(super) fn look_over(&self, git: impl Fn() -> Command, commit: &str, stop: &AtomicBool) -> Result<String, Stop> {
        let mut c = git();
        c.args(["rev-parse", "--verify"]).arg(format!("{commit}^{{commit}}"));
        let id = String::from_utf8_lossy(&output(c, None, QUICK, stop)?).trim().to_string();
        let mut c = git();
        c.args(["ls-tree", "-r", "-t", "-z", "--full-tree", &id]);
        let (mut rest, mut size, mut links, mut no) = (Vec::new(), 0, Vec::new(), None);
        run(c, None, LOOK, stop, |part| {
            size += part.len();
            rest.extend_from_slice(part);
            let end = rest.iter().rposition(|b| *b == 0).map_or(0, |i| i + 1);
            let whole: Vec<u8> = rest.drain(..end).collect();
            let found = go_through(&whole, cfg!(windows)).and_then(|l| {
                if size > MOST {
                    return Err(tr("There are more files in it than Daleris can look through.").into());
                }
                // one that doesn't end isn't waited for
                if rest.len() > LONGEST + 100 { go_through(&rest, cfg!(windows)).map(|_| l) } else { Ok(l) }
            });
            match found {
                Ok(mut l) => links.append(&mut l),
                Err(why) => no = Some(why),
            }
            no.is_none()
        })?;
        if let Some(why) = no {
            return Err(Stop::Said(why));
        }
        if cfg!(windows) && !links.is_empty() {
            let mut c = git();
            c.args(["cat-file", "--batch"]);
            let objects: String = links.iter().map(|(object, _)| format!("{object}\n")).collect();
            let said = output(c, Some(objects.into_bytes()), LOOK, stop)?;
            if let Some((_, name)) = to_a_server(&said).and_then(|i| links.get(i)) {
                return Err(Stop::Said(trf!("There's a link in it that leads to a server: {name}", name = name)));
            }
        }
        Ok(id)
    }
}

// ---------------------------------------------------------------- addresses

/// The address of a repository that may be cloned.
#[derive(Debug, Clone, PartialEq)]
pub struct Address {
    pub url: String,
    /// without its port
    pub host: String,
    /// the folders on the way to it, as they can be called here: the owner, or a group with its groups
    pub owner: Vec<String>,
    pub name: String,
    /// the same for every form of the address
    pub key: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Bad {
    /// not one of a repository
    Not,
    /// neither https nor ssh
    Way,
    Password,
}

impl Bad {
    pub fn words(self) -> &'static str {
        match self {
            Bad::Not => tr("This isn't the address of a repository"),
            Bad::Way => tr("Only addresses that start with https:// or ssh://, and those like git@example.org:owner/name"),
            Bad::Password => tr("There's a password in this address. It would stay readable in the copy's settings. Leave it out, and Git asks for it"),
        }
    }
}

impl Address {
    pub fn read(typed: &str) -> Result<Address, Bad> {
        let mut url = typed.trim().to_string();
        let odd = |c: char| c.is_control() || c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '\\' | '<' | '>');
        if url.is_empty() || url.len() > 2048 || url.starts_with('-') || url.contains(odd) || crate::fetch::percent(&url).iter().any(u8::is_ascii_control) {
            return Err(Bad::Not);
        }
        // `ext::` and the like name a program that's to be run
        if url.split(['/', '@', '[']).next().is_some_and(|s| s.contains("::")) {
            return Err(Bad::Way);
        }
        let at = match url.split_once("://") {
            Some((way, rest)) => {
                let way = way.to_ascii_lowercase();
                if !matches!(way.as_str(), "https" | "ssh") {
                    return Err(Bad::Way);
                }
                let at = rest.split('/').next().unwrap_or_default().to_string();
                url = format!("{way}://{}", rest.split(['?', '#']).next().unwrap_or_default());
                at
            }
            None => match url.split_once(':') {
                Some((at, _)) if !at.contains(['/', '[']) => at.to_string(),
                _ => return Err(Bad::Not),
            },
        };
        if let Some((who, _)) = at.rsplit_once('@') {
            if who.contains(':') {
                return Err(Bad::Password);
            }
            if who.is_empty() || who.starts_with('-') || who.contains('@') {
                return Err(Bad::Not);
            }
        }
        let web = address(&url).ok_or(Bad::Not)?;
        let host = no_port(&web.host).to_string();
        let mut parts: Vec<String> = web.repo.split('/').map(|p| String::from_utf8_lossy(&crate::fetch::percent(p)).into_owned()).collect();
        // what leads somewhere else on a disk, or is git's own
        if host.starts_with(['-', '.']) || web.repo.starts_with('-') || parts.iter().any(|p| p.contains(['/', '\\']) || matches!(p.to_ascii_lowercase().as_str(), "." | ".." | ".git")) {
            return Err(Bad::Not);
        }
        parts.iter_mut().for_each(|p| *p = as_folder(p));
        let name = parts.pop().ok_or(Bad::Not)?;
        Ok(Address { key: key_of(&web), url, host, owner: parts, name })
    }

    /// One in the address bar: that of a repository, or of a page in one, on a server of a kind that's known. Others that
    /// begin alike lead to websites and shares.
    pub fn in_passing(typed: &str, kind: impl Fn(&str) -> Kind) -> Option<Address> {
        let a = Address::read(typed).ok()?;
        if typed.trim_end_matches('/').ends_with(".git") || !a.url.contains("://") && a.url.contains('@') {
            return Some(a);
        }
        let (way, rest) = a.url.split_once("://").filter(|(w, _)| *w == "https")?;
        let mut parts = rest.trim_end_matches('/').split('/');
        let host = parts.next()?;
        let parts: Vec<&str> = parts.collect();
        let n = match kind(&host.to_ascii_lowercase()) {
            Kind::GitHub | Kind::Forgejo => 2,
            Kind::GitLab => parts.iter().position(|p| *p == "-").unwrap_or(parts.len()),
            Kind::Other => return None,
        };
        // on GitLab what comes first can be a group in a group, but never a page's own word
        (n >= 2 && parts.len() >= n).then(|| Address::read(&format!("{way}://{host}/{}", parts[..n].join("/"))).ok()).flatten()
    }
}

/// A name as a folder can have it on every system. A dot in front stays, as in `.github`.
pub fn as_folder(name: &str) -> String {
    let clean = crate::fetch::clean_name(name);
    if name.starts_with('.') && !name.starts_with("..") && name.len() > 1 { format!(".{clean}") } else { clean }
}

pub fn no_port(host: &str) -> &str {
    host.rfind(':').filter(|i| !host[*i..].contains(']')).map_or(host, |i| &host[..i])
}

fn key_of(w: &Web) -> String {
    format!("{}/{}", no_port(&w.host), w.repo).to_lowercase()
}

/// What tells whether two addresses are those of the same repository, whatever their form.
pub fn same(url: &str) -> Option<String> {
    address(url).map(|w| key_of(&w))
}

impl Web {
    pub fn key(&self) -> String {
        key_of(self)
    }
}

// ---------------------------------------------------------------- what can go wrong

/// Why something wasn't done.
#[derive(Debug, Clone, PartialEq)]
pub enum Stop {
    /// the person ended it
    Ended,
    /// the repository's own settings have a say in how git reaches the server
    Asks(Vec<(String, String)>),
    /// ssh has never seen this server, at the address
    Host(String),
    /// changes would be lost: which, and whether they could come along to the other branch
    InTheWay { text: String, along: bool },
    /// in plain words
    Said(String),
}

impl Stop {
    /// As a part of something longer.
    pub(super) fn words(self) -> String {
        match self {
            Stop::Said(s) | Stop::InTheWay { text: s, .. } => s,
            Stop::Host(url) => trf!("{host} can't be reached.", host = plain(&url)),
            Stop::Ended | Stop::Asks(_) => tr("Git is off here").into(),
        }
    }
}

impl From<Why> for Stop {
    fn from(w: Why) -> Stop {
        match w {
            Why::Git(f) => f.into(),
            // the bottom bar says more about these
            Why::Asks(_) | Why::Owner | Why::NotOne => Stop::Said(tr("Git is off here").into()),
        }
    }
}

impl From<Fail> for Stop {
    fn from(f: Fail) -> Stop {
        match f {
            Fail::Stopped => Stop::Ended,
            Fail::Late => Stop::Said(tr("Git took too long, so it was ended").into()),
            Fail::Said(s) => in_words(&s, ""),
        }
    }
}

/// What tokens begin with.
const TOKENS: [&str; 8] = ["ghp_", "gho_", "ghu_", "ghs_", "ghr_", "github_pat_", "glpat-", "glptt-"];

/// What git says, without anything that could be a password or a token.
fn clean(s: &str) -> String {
    let word = |w: &str| {
        let end = w.len() - w.chars().next_back().filter(|c| c.is_whitespace() || matches!(c, '\'' | '"')).map_or(0, char::len_utf8);
        let (word, after) = w.split_at(end);
        let mut word = word.to_string();
        if let Some(at) = word.find("://").map(|i| i + 3) {
            let host = word[at..].find('/').map_or(word.len(), |i| at + i);
            if let Some(i) = word[at..host].rfind('@') {
                word.replace_range(at..=at + i, "");
            }
            if let Some(i) = word.find('?') {
                word.truncate(i);
            }
        }
        if TOKENS.iter().any(|t| word.contains(t)) {
            word = "***".into();
        }
        word + after
    };
    plain(&s.split_inclusive([' ', '\t', '\n', '\'', '"']).map(word).collect::<String>())
}

/// Files one below the other, but not all of very many.
pub(super) fn some_of(all: &[String]) -> String {
    all.iter().take(5).cloned().chain((all.len() > 5).then(|| trn!(all.len() - 5, "and {n} more", "and {n} more"))).collect::<Vec<_>>().join("\n")
}

pub(super) fn there_already(files: &[String]) -> String {
    format!("{}\n\n{}", tr("These are in the folder already, and would be overwritten. Move or rename them first:"), some_of(files))
}

/// What git said, in words for a person. `host` is the server it was about.
fn in_words(said: &str, host: &str) -> Stop {
    // the server can say anything, and it's not to be taken for git's own words
    let own: String = said.lines().filter(|l| !l.starts_with("remote:")).map(|l| format!("{l}\n")).collect();
    let has = |s: &str| own.contains(s);
    let any = |all: &[&str]| all.iter().any(|s| own.contains(s));
    let files = || {
        let all: Vec<String> = said.lines().filter_map(|l| l.strip_prefix('\t')).map(clean).collect();
        some_of(&all)
    };
    // what a file couldn't be written, made or taken away for
    let at_file = || own.lines().find_map(|l| ["unable to unlink old ", "unable to unlink ", "unable to create file ", "unable to write file ", "failed to remove "].iter().find_map(|s| l.split_once(s)).and_then(|(_, r)| r.rsplit_once(": "))).map(|(f, _)| clean(f.trim_matches('\''))); // i18n-ignore: git's words
    let host = if host.is_empty() { tr("The server") } else { host };
    let s = if has("REMOTE HOST IDENTIFICATION HAS CHANGED") { // i18n-ignore: ssh's words
        trf!("{host} doesn't identify itself as it did before. Somebody may be in between, or it was set up anew. Ask whoever runs it. If it's right, take its old line out of the file known_hosts in the folder .ssh.", host = host)
    } else if any(&["would be overwritten by checkout", "would be overwritten by merge", "would be removed by checkout", "would lose untracked files in them", "them before you "]) { // i18n-ignore: git's words
        return Stop::InTheWay { text: format!("{}\n\n{}", tr("Changes in these files would be lost:"), files()), along: false };
    } else if any(&["you need to resolve your current index first", "cannot switch branch while", "You have not concluded your merge", "unmerged"]) { // i18n-ignore: git's words
        tr("Something begun here isn't finished, such as a merge. Finish it or give it up first, in a Git client or a terminal.").into()
    } else if any(&["Not possible to fast-forward", "Diverging branches"]) { // i18n-ignore: git's words
        tr("Both sides have moved on: there are commits here that the server doesn't have, and the other way round. Bringing them together takes a merge or a rebase, in a Git client or a terminal.").into()
    } else if any(&["(fetch first)", "(non-fast-forward)"]) { // i18n-ignore: git's words
        tr("The server has commits that aren't here. Pull first.").into()
    } else if any(&["already checked out at", "already used by worktree"]) { // i18n-ignore: git's words
        tr("This branch is checked out in another folder.").into()
    } else if has("is not a valid branch name") { // i18n-ignore: git's words
        tr("A branch can't have this name.").into()
    } else if has("already exists") && has("branch") { // i18n-ignore: git's words
        tr("There's a branch with this name already.").into()
    } else if any(&["terminal prompts disabled", "could not read Username", "could not read Password", "Authentication failed"]) { // i18n-ignore: git's words
        if host == "github.com" {
            tr("GitHub wants you to sign in. Do that with Git Credential Manager, which comes with Git for Windows, or with \"gh auth login\" in a terminal, and try again.").into()
        } else {
            trf!("{host} wants you to sign in. Do that with Git Credential Manager, or once with Git in a terminal, and try again.", host = host)
        }
    } else if has("Permission denied (") { // i18n-ignore: ssh's words
        trf!("{host} doesn't know your SSH key. Add its public part to your account there. If the key has a password, load it into the SSH agent first.", host = host)
    } else if any(&["Repository not found", "does not appear to be a git repository", "returned error: 404"]) || said.contains("The project you were looking for could not be found") || has("fatal: repository") && has("not found") { // i18n-ignore: the words of git and servers
        trf!("{host} has no such repository, or doesn't let you see it.", host = host)
    } else if has("returned error: 403") { // i18n-ignore: git's words
        trf!("Your account at {host} may not do this.", host = host)
    } else if any(&["Could not resolve", "Failed to connect", "Couldn't connect", "Connection refused", "timed out", "Connection reset", "No route to host", "Network is unreachable", "Operation too slow", "Connection closed"]) { // i18n-ignore: the words of git, curl and ssh
        trf!("{host} can't be reached.", host = host)
    } else if any(&["SSL certificate", "certificate verify failed", "SEC_E_", "CERT_"]) { // i18n-ignore: the words of git and curl
        trf!("{host} has no valid certificate, so nobody knows whether it's the right one.", host = host)
    } else if any(&["No space left on device", "not enough space", "Disk quota exceeded"]) { // i18n-ignore: the system's words
        tr("There's no room left on the drive.").into()
    } else if let Some(name) = own.lines().find_map(|l| l.split_once("invalid path '")?.1.strip_suffix('\'')) { // i18n-ignore: git's words
        trf!("There's a file in it with a name that can't be here: {name}", name = clean(name))
    } else if any(&["Filename too long", "File name too long"]) { // i18n-ignore: the system's words
        tr("There's a file in it whose path is too long for this folder. A shorter one, near the top of the drive, may do.").into()
    } else if any(&["' not allowed", "disabled in libcurl", "Protocol \"http\""]) { // i18n-ignore: git's words
        tr("It leads to an address that's neither https nor ssh, which Daleris doesn't follow.").into()
    } else if let Some(f) = at_file() {
        trf!("Git couldn't change {name}. It may be open in another program, or not yours to change.", name = f)
    } else if let Some(l) = own.lines().find(|l| l.contains("[remote rejected]")) { // i18n-ignore: git's words
        let why: Vec<String> = said.lines().filter_map(|l| l.strip_prefix("remote:")).map(|l| clean(l.trim()).trim_start_matches("error: ").to_string()).filter(|l| !l.is_empty()).take(4).collect();
        let short = || l.rsplit_once('(').map(|l| clean(l.1.trim_end_matches(')'))).unwrap_or_default();
        let why = if why.is_empty() { short() } else { why.join("\n") };
        trf!("The server refused it: {reason}", reason = why)
    } else {
        let line = |start: &str| own.lines().rev().find_map(|l| l.trim().strip_prefix(start));
        let last = line("fatal: ").or_else(|| line("error: ")).or_else(|| said.lines().rev().find(|l| !l.trim().is_empty())).unwrap_or_default();
        trf!("Git couldn't: {error}", error = clean(last).trim())
    };
    Stop::Said(s)
}

// ---------------------------------------------------------------- how far it is

/// How much of it is done, from 0 to 1, and the bytes a second.
pub type Told = (f32, u64);

/// Reads git's progress, whatever pieces it comes in.
#[derive(Default)]
struct Meter(Vec<u8>);

impl Meter {
    fn take(&mut self, part: &[u8]) -> Option<Told> {
        self.0.extend_from_slice(part);
        let end = self.0.iter().rposition(|b| matches!(b, b'\r' | b'\n'))?;
        let done: Vec<u8> = self.0.drain(..=end).collect();
        done.split(|b| matches!(b, b'\r' | b'\n')).rev().find_map(|l| told(&String::from_utf8_lossy(l)))
    }
}

fn told(line: &str) -> Option<Told> {
    let (what, rest) = line.split_once(':')?;
    // where each part of the work begins and ends on the bar
    let (from, to) = match what.trim() {
        "Receiving objects" => (0.0, 0.85), // i18n-ignore: git's words
        "Resolving deltas" => (0.85, 0.9), // i18n-ignore: git's words
        "Updating files" | "Filtering content" => (0.9, 1.0), // i18n-ignore: git's words
        "Writing objects" | "Unpacking objects" => (0.0, 1.0), // i18n-ignore: git's words
        _ => return None,
    };
    let done: f32 = rest.split_once('%')?.0.trim().parse().ok()?;
    let speed = || {
        let (n, unit) = rest.split_once('|')?.1.split(',').next()?.trim().strip_suffix("/s")?.split_once(' ')?;
        let each = match unit {
            "KiB" => 1 << 10,
            "MiB" => 1 << 20,
            "GiB" => 1 << 30,
            _ => 1,
        };
        Some((n.parse::<f64>().ok()? * f64::from(each)) as u64)
    };
    Some((from + (to - from) * done.clamp(0.0, 100.0) / 100.0, speed().unwrap_or(0)))
}

// ---------------------------------------------------------------- the way to a server

/// The settings in a repository's own configuration that decide what's run to reach a server, what the server is, and
/// whether it's believed.
fn network(values: &[(String, String)]) -> Vec<(String, String)> {
    let counts = |key: &str| {
        let (section, rest) = key.split_once('.').unwrap_or((key, ""));
        let name = rest.rsplit('.').next().unwrap_or_default();
        match section {
            "credential" => name == "helper",
            "core" => matches!(name, "sshcommand" | "askpass" | "gitproxy" | "alternaterefscommand"),
            "ssh" => name == "variant",
            // the proxy, the certificates, and much more. These few only tune it
            "http" => !matches!(name, "postbuffer" | "version" | "lowspeedlimit" | "lowspeedtime" | "maxrequests" | "maxrequestbuffer" | "minsessions" | "useragent" | "extraheader"),
            "url" => matches!(name, "insteadof" | "pushinsteadof"),
            "remote" => matches!(name, "uploadpack" | "receivepack" | "vcs" | "proxy" | "proxyauthmethod"),
            UNREAD => rest.is_empty(),
            _ => false,
        }
    };
    let mut out: Vec<(String, String)> = values.iter().filter(|(k, v)| !v.is_empty() && counts(k)).cloned().collect();
    out.sort();
    out.dedup();
    out
}

/// What the person's own terminal says about the way to a server. All else that begins with GIT_ stays out.
const OWN_WAY: [&str; 8] = ["GIT_SSH", "GIT_SSH_COMMAND", "GIT_SSH_VARIANT", "GIT_ASKPASS", "GIT_SSL_CAINFO", "GIT_SSL_CAPATH", "GIT_SSL_VERSION", "GIT_PROXY_SSL_CAINFO"];

impl Git {
    /// Git with the way to a server open: https and ssh, and nothing else. `quiet`: nobody asked for it, so no window to
    /// sign in comes up either.
    pub(super) fn out(&self, dir: &Path, place: Option<&Place>, quiet: bool) -> Command {
        let ssh = self.ssh(dir, place);
        let mut c = self.command(dir, place);
        for name in OWN_WAY {
            if let Some(v) = std::env::var_os(name) {
                c.env(name, v);
            }
        }
        // in tests: a server that's a folder
        let ways = if cfg!(test) && self.global.is_some() { "https:ssh:file" } else { "https:ssh" };
        c.env("GIT_ALLOW_PROTOCOL", ways).env_remove("GIT_NO_LAZY_FETCH");
        for set in ["protocol.ext.allow=never", "transfer.bundleURI=false", "submodule.recurse=false", "gc.auto=0", "maintenance.auto=false", "http.lowSpeedLimit=1", "http.lowSpeedTime=90"] {
            c.args(["-c", set]);
        }
        if let Some(s) = ssh {
            c.env("GIT_SSH_COMMAND", s);
        }
        if quiet {
            c.env("GIT_ASKPASS", "").env("SSH_ASKPASS", "").env("GCM_INTERACTIVE", "never").args(["-c", "credential.interactive=false"]);
        }
        c
    }

    /// The command for ssh: the person's own, or ssh, told to ask nothing. None when it's another kind of program.
    fn ssh(&self, dir: &Path, place: Option<&Place>) -> Option<String> {
        let own = std::env::var("GIT_SSH_COMMAND").ok().filter(|s| !s.trim().is_empty()).or_else(|| {
            let mut c = self.command(dir, place);
            c.args(["config", "--get", "core.sshCommand"]);
            let s = output(c, None, QUICK, &AtomicBool::new(false)).ok()?;
            Some(String::from_utf8_lossy(&s).trim().to_string()).filter(|s| !s.is_empty())
        });
        if own.is_none() && std::env::var_os("GIT_SSH").is_some() {
            return None;
        }
        let own = own.unwrap_or_else(|| "ssh".into());
        // PuTTY's, which has no such options
        if own.to_lowercase().contains("plink") {
            return None;
        }
        Some(own + " -o BatchMode=yes -o ConnectTimeout=20 -o ServerAliveInterval=15 -o ServerAliveCountMax=6") // i18n-ignore: ssh's options
    }

    /// Runs one, telling how far it is.
    fn go(&self, c: Command, most: Duration, stop: &AtomicBool, url: &str, mut tell: impl FnMut(Told) + Send + 'static) -> Result<(), Stop> {
        let mut meter = Meter::default();
        let heard = move |part: &[u8]| {
            if let Some(t) = meter.take(part) {
                tell(t);
            }
        };
        run_heard(c, None, most, stop, |_| true, heard).map_err(|f| match f {
            Fail::Said(s) if s.contains("Host key verification failed") && !s.contains("HAS CHANGED") && !url.is_empty() => Stop::Host(url.to_string()), // i18n-ignore: ssh's words
            Fail::Said(s) => in_words(&s, address(url).as_ref().map_or("", |w| no_port(&w.host))),
            f => f.into(),
        })
    }
}

// ---------------------------------------------------------------- a server ssh hasn't seen

/// A server's key, as it was shown.
#[derive(Debug, Clone)]
pub struct HostKey {
    ///`SHA256:...` and its kind
    pub print: String,
    lines: String,
}

/// Where ssh goes for an address, and the port when it has one.
fn ssh_goal(url: &str) -> Option<(String, Option<String>)> {
    Address::read(url).ok()?;
    let (at, port) = match url.split_once("://") {
        Some((_, rest)) => {
            let at = rest.split('/').next()?;
            let host = no_port(at);
            (host.to_string(), at[host.len()..].strip_prefix(':').map(str::to_string))
        }
        None => (url.split_once(':')?.0.to_string(), None),
    };
    // into a line for the shell, so only what a name and a server's address are made of
    let fine = |s: &str| s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '@' | ':' | '[' | ']'));
    (fine(&at) && port.as_ref().is_none_or(|p| p.parse::<u16>().is_ok())).then(|| (at.replace(['[', ']'], ""), port))
}

impl Git {
    /// Asks a server for its key, with ssh as it would be used, into a file of its own, and signs in to nothing.
    pub fn host_key(&self, url: &str) -> Option<HostKey> {
        let (goal, port) = ssh_goal(url)?;
        let dir = self.exe.parent()?;
        let ssh = self.ssh(dir, None)?;
        static RUN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let own = std::env::temp_dir().join(format!("daleris-host-{}-{}-{}", std::process::id(), crate::history::now(), RUN.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir(&own).ok()?;
        let file = own.join("keys");
        let port = port.map(|p| format!("-p {p}")).unwrap_or_default();
        // run by git, which on Windows brings ssh along where nobody else finds it
        let line = format!("!{ssh} -o StrictHostKeyChecking=accept-new -o HashKnownHosts=no -o PreferredAuthentications=none -o ControlPath=none -o GlobalKnownHostsFile=/dev/null -o \"UserKnownHostsFile=\\\"$DALERIS_KEYS\\\"\" {port} -- {goal} exit >/dev/null 2>&1; ssh-keygen -l -f \"$DALERIS_KEYS\"");
        let mut c = self.command(dir, None);
        c.env("DALERIS_KEYS", file.to_string_lossy().replace('\\', "/")).arg("-c").arg(format!("alias.daleris-host-key={line}")).arg("daleris-host-key");
        let print = output(c, None, Duration::from_secs(40), &AtomicBool::new(false)).ok();
        let lines = std::fs::read_to_string(&file).unwrap_or_default();
        let _ = std::fs::remove_dir_all(&own);
        let print = text(&print?);
        let mut parts = print.split_whitespace();
        let print = parts.find(|p| p.starts_with("SHA256:"))?.to_string();
        let kind = parts.next_back().unwrap_or_default().trim_matches(['(', ')']).to_string();
        // one key was shown, so one goes in
        let line = lines.lines().find(|l| !l.trim().is_empty() && !l.starts_with('#'))?;
        Some(HostKey { print: format!("{print} {kind}"), lines: format!("{line}\n") })
    }
}

/// The home folder as ssh finds it: that of the account, whatever HOME says. The one Git brings to Windows goes by HOME.
fn ssh_home() -> Option<PathBuf> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let mut buf = vec![0; 16 << 10];
        let mut found = std::ptr::null_mut();
        // SAFETY: plain memory for the call to fill in, and what it points to is in `buf`, which outlives its use
        unsafe {
            let mut entry: libc::passwd = std::mem::zeroed();
            if libc::getpwuid_r(libc::getuid(), &mut entry, buf.as_mut_ptr(), buf.len(), &mut found) == 0 && !found.is_null() && !entry.pw_dir.is_null() {
                return Some(PathBuf::from(std::ffi::OsStr::from_bytes(std::ffi::CStr::from_ptr(entry.pw_dir).to_bytes())));
            }
        }
        std::env::home_dir()
    }
    #[cfg(not(unix))]
    std::env::var_os("HOME").map(PathBuf::from).filter(|h| h.is_absolute()).or_else(std::env::home_dir)
}

impl HostKey {
    /// Puts it with the servers the person's ssh knows.
    pub fn trust(&self) -> std::io::Result<()> {
        self.trust_in(&ssh_home().ok_or(std::io::ErrorKind::NotFound)?.join(".ssh"))
    }

    fn trust_in(&self, dir: &Path) -> std::io::Result<()> {
        if !dir.is_dir() {
            std::fs::create_dir_all(dir)?;
            #[cfg(unix)]
            std::fs::set_permissions(dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
        }
        let file = dir.join("known_hosts");
        // the last line of one that was edited by hand may not have ended
        let open = std::fs::read(&file).is_ok_and(|b| b.last().is_some_and(|l| *l != b'\n'));
        let mut f = std::fs::OpenOptions::new().append(true).create(true).open(&file)?;
        f.write_all(format!("{}{}", if open { "\n" } else { "" }, self.lines).as_bytes())
    }
}

// ---------------------------------------------------------------- clone

/// Takes away what a clone that wasn't finished left, and the folders made for it when nothing else is in them.
fn take_away(to: &Path, made: &[PathBuf]) {
    for i in 0..30 {
        match std::fs::remove_dir_all(to) {
            Ok(()) => break,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
            // on Windows a virus scanner may still be reading it, and git's own files can't be written to
            Err(e) => {
                if i == 29 {
                    log::warn!("an unfinished clone couldn't be taken away: {e}");
                }
                #[cfg(windows)]
                may_be_written(to);
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
    for d in made {
        let _ = std::fs::remove_dir(d);
    }
}

/// On Windows a virus scanner may still be reading a file in it.
fn give_name(own: &Path, to: &Path) -> std::io::Result<()> {
    let mut left = if cfg!(windows) { 30 } else { 0 };
    loop {
        match crate::fileops::rename_no_replace(own, to) {
            Err(e) if left > 0 && e.kind() == std::io::ErrorKind::PermissionDenied => {
                left -= 1;
                std::thread::sleep(Duration::from_millis(100));
            }
            done => return done,
        }
    }
}

#[cfg(windows)]
fn may_be_written(dir: &Path) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(kind) = e.file_type() else { continue };
        if kind.is_dir() {
            may_be_written(&e.path());
        } else if let (true, Ok(m)) = (kind.is_file(), e.metadata()) {
            let mut p = m.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            p.set_readonly(false);
            let _ = std::fs::set_permissions(e.path(), p);
        }
    }
}

impl Git {
    /// Clones it to `to`, which must not be there yet, and isn't there afterwards unless all went well.
    pub fn clone_to(&self, url: &str, to: &Path, stop: &AtomicBool, tell: impl FnMut(Told) + Send + Clone + 'static) -> Result<(), Stop> {
        let failed = |e: std::io::Error| match e.kind() {
            std::io::ErrorKind::AlreadyExists => Stop::Said(trf!("There's already something called {name} there.", name = to.file_name().unwrap_or_default().to_string_lossy())),
            _ => Stop::Said(trf!("Couldn't create {folder}: {error}", folder = to.display(), error = e)),
        };
        let parent = to.parent().filter(|_| to.is_absolute()).ok_or_else(|| failed(std::io::ErrorKind::InvalidInput.into()))?;
        if to.symlink_metadata().is_ok() {
            return Err(failed(std::io::ErrorKind::AlreadyExists.into()));
        }
        let made: Vec<PathBuf> = parent.ancestors().take_while(|p| !p.exists()).map(Path::to_path_buf).collect();
        std::fs::create_dir_all(parent).map_err(failed)?;
        // It gets its name once it's whole: when Daleris is killed in between, what's left isn't taken for a copy. Made
        // here, so nothing that was there before is ever written into or taken away. No shorter than its own name, so that
        // git says now when a path is too long
        let wide = to.file_name().unwrap_or_default().to_string_lossy().chars().count().saturating_sub(16);
        let own = (0..100).map(|n| parent.join(format!(".daleris-{}-{n:0wide$}", std::process::id()))).find_map(|p| match std::fs::create_dir(&p) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => None,
            made => Some(made.map(|()| p)),
        });
        let own = match own.unwrap_or_else(|| Err(std::io::ErrorKind::Other.into())) {
            Ok(p) => p,
            Err(e) => {
                made.iter().for_each(|d| drop(std::fs::remove_dir(d)));
                return Err(failed(e));
            }
        };
        let done = self.clone_into(url, &own, stop, tell).and_then(|()| give_name(&own, to).map_err(failed));
        if done.is_err() {
            take_away(&own, &made);
        }
        done
    }

    fn clone_into(&self, url: &str, to: &Path, stop: &AtomicBool, tell: impl FnMut(Told) + Send + Clone + 'static) -> Result<(), Stop> {
        // from where git itself is: the folder it goes to may be in a repository, which has no say in this
        let mut c = self.out(self.exe.parent().unwrap_or(&self.exe), None, false);
        // the files come afterwards, once it's known which filters they would go through
        c.args(["clone", "--progress", "--no-checkout", "--no-recurse-submodules", "--"]).arg(url).arg(to);
        self.go(c, Duration::MAX, stop, url, tell.clone())?;
        let place = Place { top: to.to_path_buf(), dir: to.join(".git"), common: to.join(".git") };
        let ask = |args: &[&str]| {
            let mut c = self.command(to, Some(&place));
            c.args(args);
            output(c, None, QUICK, stop)
        };
        // what's checked out is a branch, with a name git takes: the server had a say in it
        let head = ask(&["symbolic-ref", "--quiet", "HEAD"]).map(|h| String::from_utf8_lossy(&h).trim_end_matches(['\r', '\n']).to_string());
        if !head.is_ok_and(|h| h.starts_with("refs/heads/") && ask(&["check-ref-format", &h]).is_ok()) {
            return Err(if stop.load(Ordering::Relaxed) { Stop::Ended } else { Stop::Said(tr("The server names no branch to check out, or one that Git doesn't take.").into()) });
        }
        if ask(&["rev-parse", "--quiet", "--verify", "HEAD^{commit}"]).is_err() {
            // one that's empty has nothing to put there
            return if stop.load(Ordering::Relaxed) { Err(Stop::Ended) } else { Ok(()) };
        }
        // the folder is new and nobody else's, so HEAD stays at what's looked at here
        self.look_over(|| self.command(to, Some(&place)), "HEAD", stop)?;
        let mut c = self.out(to, Some(&place), false);
        no_filters(&mut c, &settings(&ask(&["config", "--includes", "--list", "-z"])?));
        c.args(["checkout", "--progress", "--force", "HEAD", "--"]);
        self.go(c, Duration::MAX, stop, url, tell)
    }
}

/// Switches off every filter but Git LFS's own. They're the person's, but which files go through them the repository says.
fn no_filters(c: &mut Command, values: &[(String, String)]) {
    let mut names: Vec<String> = programs(values).iter().filter_map(|(k, _)| Some(k.strip_prefix("filter.")?.rsplit_once('.')?.0.to_string())).collect();
    names.dedup();
    let mut n = 0;
    // not with -c, as a name can have an equals sign in it
    for name in names {
        for (what, value) in [("clean", ""), ("smudge", ""), ("process", ""), ("required", "false")] {
            c.env(format!("GIT_CONFIG_KEY_{n}"), format!("filter.{name}.{what}")).env(format!("GIT_CONFIG_VALUE_{n}"), value);
            n += 1;
        }
    }
    c.env("GIT_CONFIG_COUNT", n.to_string());
}

// ---------------------------------------------------------------- files that are open elsewhere

/// Stops when another program has one of these open so that it can't be replaced, as Word does on Windows. Git would do
/// the others and leave that one as it was, and after a switch not even say so.
pub(super) fn all_free<P: AsRef<[u8]>>(top: &Path, paths: impl IntoIterator<Item = P>) -> Result<(), Stop> {
    let held: Vec<String> = paths.into_iter().filter(|p| is_held(&top.join(os(p.as_ref())))).map(|p| shown(p.as_ref())).collect();
    if held.is_empty() {
        return Ok(());
    }
    Err(Stop::Said(format!("{}\n\n{}", tr("Nothing has changed, as these files are open in another program. Close them there first:"), some_of(&held))))
}

#[cfg(windows)]
fn is_held(p: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    const DELETE: u32 = 0x1_0000;
    /// the folder or the link itself
    const AS_IT_IS: u32 = 0x0220_0000;
    const SHARING_VIOLATION: i32 = 32;
    std::fs::OpenOptions::new().access_mode(DELETE).share_mode(7).custom_flags(AS_IT_IS).open(p).is_err_and(|e| e.raw_os_error() == Some(SHARING_VIOLATION))
}

#[cfg(not(windows))]
fn is_held(_: &Path) -> bool {
    false
}

impl Git {
    /// Why git wouldn't write its files. What it ignores no stash would take out of the way, so that's said by itself. `c`
    /// is git in the same repository.
    fn refused(&self, mut c: Command, why: Fail) -> Stop {
        let files: Vec<PathBuf> = match &why {
            Fail::Said(s) => s.lines().filter_map(|l| l.strip_prefix('\t')).map(|l| os(l.as_bytes())).collect(),
            _ => Vec::new(),
        };
        let stop = Stop::from(why);
        if files.is_empty() || !matches!(stop, Stop::InTheWay { .. }) {
            return stop;
        }
        c.env("GIT_LITERAL_PATHSPECS", "1").args(["ls-files", "--others", "--ignored", "--exclude-standard", "-z", "--"]).args(files);
        let ignored = output(c, None, LOOK, &AtomicBool::new(false)).unwrap_or_default();
        let ignored: Vec<String> = ignored.split(|b| *b == 0).filter(|p| !p.is_empty()).map(shown).collect();
        if ignored.is_empty() { stop } else { Stop::Said(there_already(&ignored)) }
    }

    /// The same for what differs between what's checked out and `goal`.
    fn free_for(&self, top: &Path, git: impl Fn() -> Command, goal: &str) -> Result<(), Stop> {
        if cfg!(not(windows)) {
            return Ok(());
        }
        let mut c = git();
        c.args(["diff-tree", "-r", "-z", "--name-only", "--no-renames", "HEAD", goal]);
        // before the first commit there's nothing to compare with
        let list = output(c, None, LOOK, &AtomicBool::new(false)).unwrap_or_default();
        all_free(top, list.split(|b| *b == 0).filter(|p| !p.is_empty()))
    }
}

// ---------------------------------------------------------------- branches

/// A branch that can be switched to.
#[derive(Debug, Clone, PartialEq)]
pub struct Branch {
    pub name: String,
    /// where it is, when it isn't here yet
    pub remote: Option<String>,
}

/// Where to switch to.
#[derive(Debug, Clone, PartialEq)]
pub enum To {
    Branch(Branch),
    /// a new one, from what's checked out
    New(String),
}

/// What there is to do with a server.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Step {
    Fetch,
    Pull,
    Push,
}

impl Known {
    /// The remote a branch goes with, or else origin, or else the first.
    pub fn remote(&self, branch: Option<&str>) -> Option<&str> {
        let all: Vec<&str> = self.values.iter().filter_map(|(n, _)| n.strip_prefix("remote.")?.strip_suffix(".url")).collect();
        let own = branch.and_then(|b| self.value(&format!("branch.{b}.remote")));
        own.filter(|r| all.contains(r)).or_else(|| all.iter().find(|r| **r == "origin").or(all.first()).copied()).filter(|r| !r.starts_with('-'))
    }

    /// What's asked before it goes to a server.
    pub(super) fn may_go(&self, trusted: Option<&str>) -> Result<(), Stop> {
        let asks = network(&self.values);
        if asks.is_empty() || trusted == Some(&trust(&asks)) { Ok(()) } else { Err(Stop::Asks(asks)) }
    }
}

impl Git {
    /// All of them, the ones here first, each kind with the latest first.
    pub fn branches(&self, k: &Known) -> Result<Vec<Branch>, Fail> {
        let mut c = self.command(&k.place.top, Some(&k.place));
        c.args(["for-each-ref", "--sort=-committerdate", "--format=%(refname)%00%(symref)", "--", "refs/heads", "refs/remotes"]);
        let out = output(c, None, QUICK, &AtomicBool::new(false))?;
        let mut remotes: Vec<&str> = k.values.iter().filter_map(|(n, _)| n.strip_prefix("remote.")?.strip_suffix(".url")).collect();
        // a remote can have a slash in its name
        remotes.sort_by_key(|r| std::cmp::Reverse(r.len()));
        let (mut here, mut there): (Vec<Branch>, Vec<Branch>) = Default::default();
        for l in String::from_utf8_lossy(&out).lines() {
            let Some((name, "")) = l.trim_end_matches('\r').split_once('\0') else { continue };
            if let Some(b) = name.strip_prefix("refs/heads/") {
                here.push(Branch { name: b.into(), remote: None });
            } else if let Some((r, b)) = name.strip_prefix("refs/remotes/").and_then(|n| remotes.iter().find_map(|r| Some((*r, n.strip_prefix(*r)?.strip_prefix('/')?)))) {
                there.push(Branch { name: b.into(), remote: Some(r.into()) });
            }
        }
        there.retain(|t| !here.iter().any(|h| h.name == t.name));
        here.append(&mut there);
        // git takes one like that for an option
        here.retain(|b| !b.name.starts_with('-'));
        Ok(here)
    }

    /// The repository as it is now, when the programs in its settings are none, or the ones that were said yes to.
    pub(super) fn ready(&self, top: &Path, trusted: Option<&str>, stop: &AtomicBool) -> Result<Known, Stop> {
        let k = self.know(top, stop)?;
        let asks = programs(&k.values);
        if !asks.is_empty() && trusted != Some(&trust(&asks)) {
            return Err(Why::Asks(asks).into());
        }
        Ok(k)
    }

    /// Switches to a branch. Git refuses when that would lose something, also a file it ignores.
    pub fn switch(&self, top: &Path, to: &To, trusted: Option<&str>, trusted_net: Option<&str>) -> Result<(), Stop> {
        let never = AtomicBool::new(false);
        let k = self.ready(top, trusted, &never)?;
        // what's missing in a partial copy is fetched now
        let partial = k.value("extensions.partialclone").is_some();
        if partial {
            k.may_go(trusted_net)?;
        }
        let git = || if partial { self.out(top, Some(&k.place), false) } else { self.command(top, Some(&k.place)) };
        let go = |args: &[&str]| {
            let mut c = git();
            c.args(["-c", "submodule.recurse=false"]).args(args);
            output(c, None, LONG, &never).map(drop).map_err(|f| self.refused(git(), f))
        };
        match to {
            To::New(name) | To::Branch(Branch { name, .. }) if name.is_empty() || name.starts_with('-') => Err(Stop::Said(tr("A branch can't have this name.").into())),
            // from what's checked out, so no file changes
            To::New(name) => go(&["switch", "--quiet", "--no-guess", "--no-track", "-c", name]),
            To::Branch(Branch { name, remote }) => {
                // made first: a fetch in the meantime moves the server's, but not this one
                if let Some(r) = remote {
                    go(&["branch", "--quiet", "--track", name, &format!("refs/remotes/{r}/{name}")])?;
                }
                let done = self.look_over(git, &format!("refs/heads/{name}"), &never).and_then(|id| self.free_for(top, git, &id)).and_then(|()| go(&["switch", "--quiet", "--no-guess", "--no-overwrite-ignore", name]));
                if done.is_err() && remote.is_some() {
                    let _ = go(&["branch", "--quiet", "-D", name]);
                }
                done
            }
        }
    }

    /// Fetch, pull or push, for the branch that's checked out. A pull only goes forward, and a push never overwrites.
    pub fn step(&self, top: &Path, what: Step, trusted: Option<&str>, trusted_net: Option<&str>, quiet: bool, stop: &AtomicBool, tell: impl FnMut(Told) + Send + Clone + 'static) -> Result<(), Stop> {
        let k = self.ready(top, trusted, stop)?;
        k.may_go(trusted_net)?;
        let ask = |args: &[&str]| {
            let mut c = self.command(top, Some(&k.place));
            c.args(args);
            output(c, None, QUICK, stop).ok().map(|o| String::from_utf8_lossy(&o).trim().to_string()).filter(|o| !o.is_empty())
        };
        let branch = ask(&["symbolic-ref", "--quiet", "HEAD"]).and_then(|b| b.strip_prefix("refs/heads/").map(str::to_string));
        let no_server = || Stop::Said(tr("This repository isn't connected to a server").into());
        let remote = k.remote(branch.as_deref()).ok_or_else(no_server)?;
        let url = ask(&["ls-remote", "--get-url", "--", remote]).ok_or_else(no_server)?;
        let mut c = self.out(top, Some(&k.place), quiet);
        if what == Step::Push {
            let b = branch.ok_or_else(|| Stop::Said(tr("No branch is checked out").into()))?;
            let of = |what: &str| k.value(&format!("branch.{b}.{what}"));
            // as people set it who push to a copy of their own
            let to = of("pushremote").or(k.value("remote.pushdefault")).unwrap_or(remote);
            let follows = of("merge").filter(|_| of("remote") == Some(to));
            if let Some(m) = follows.and_then(|m| m.strip_prefix("refs/heads/")).filter(|m| *m != b) {
                return Err(Stop::Said(trf!("This branch follows {branch}, which has another name. Where to push it is for a Git client or a terminal to say.", branch = plain(m))));
            }
            if to.starts_with('-') {
                return Err(no_server());
            }
            c.args(["push", "--progress", "--no-force", "--no-verify", "--no-signed", "--recurse-submodules=no"]);
            if of("merge").is_none() {
                c.arg("--set-upstream");
            }
            c.args(["--", to]).arg(format!("refs/heads/{b}:refs/heads/{b}"));
            let url = ask(&["ls-remote", "--get-url", "--", to]).unwrap_or(url);
            return self.go(c, Duration::MAX, stop, &url, tell);
        }
        c.args(["fetch", "--progress", "--no-recurse-submodules", "--", remote]);
        self.go(c, if quiet { UNSEEN } else { Duration::MAX }, stop, &url, tell)?;
        if what == Step::Fetch {
            return Ok(());
        }
        let partial = k.value("extensions.partialclone").is_some();
        let git = || if partial { self.out(top, Some(&k.place), quiet) } else { self.command(top, Some(&k.place)) };
        self.forward(top, git, stop)
    }

    /// To what was fetched of the branch it follows, when nothing here is in the way of that.
    pub(super) fn forward(&self, top: &Path, git: impl Fn() -> Command, stop: &AtomicBool) -> Result<(), Stop> {
        let mut c = git();
        c.args(["rev-parse", "--quiet", "--verify", "@{upstream}"]);
        if let Err(Fail::Said(_)) = output(c, None, QUICK, stop) {
            return Err(Stop::Said(tr("The server has no such branch yet").into()));
        }
        let goal = self.look_over(&git, "@{upstream}", stop)?;
        self.free_for(top, &git, &goal)?;
        // from here on it isn't ended halfway
        let mut c = git();
        c.args(["-c", "submodule.recurse=false", "merge", "--ff-only", "--quiet", "--no-stat", "--no-autostash", "--no-verify-signatures", "--no-overwrite-ignore", &goal]);
        output(c, None, LONG, &AtomicBool::new(false)).map(drop).map_err(|f| self.refused(git(), f))
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::Repo;
    use super::*;

    static NEVER: AtomicBool = AtomicBool::new(false);

    fn said(r: Result<(), Stop>) -> String {
        match r {
            Err(Stop::Said(s) | Stop::InTheWay { text: s, .. }) => s,
            r => panic!("{r:?}"),
        }
    }

    impl Repo {
        /// A server with what's committed here, which `origin` leads to.
        fn server(&self) -> String {
            self.git(&["clone", "-q", "--bare", ".", "../server"]);
            let url = self.base.join("server").display().to_string();
            self.git(&["remote", "add", "origin", &url]);
            self.git(&["fetch", "-q", "origin"]);
            self.git(&["branch", "-q", "--set-upstream-to=origin/main"]);
            url
        }

        fn clone_here(&self, url: &str, name: &str) -> Result<(), Stop> {
            self.git.clone_to(url, &self.base.join(name), &NEVER, |_| {})
        }

        fn do_step(&self, s: Step) -> Result<(), Stop> {
            self.git.step(&self.top, s, None, None, false, &NEVER, |_| {})
        }

        fn go_to(&self, name: &str, remote: Option<&str>) -> Result<(), Stop> {
            self.git.switch(&self.top, &To::Branch(Branch { name: name.into(), remote: remote.map(String::from) }), None, None)
        }

        fn status_of(&self, top: &Path) -> Status {
            self.git.look(top, None, None, true, None, &NEVER).status.unwrap()
        }

        fn on(&self) -> String {
            self.status_of(&self.top).head.name()
        }
    }

    #[test]
    fn versions_that_clone() {
        for (said, fine) in [
            ("git version 2.39.5", true),
            ("git version 2.39.5 (Apple Git-154)", true),
            ("git version 2.56.1.windows.1", true),
            ("git version 3.0.0", true),
            ("git version 2.38.9", false),
            ("git version 2.9.5", false),
            ("git version 1.40", false),
            ("", false),
        ] {
            assert_eq!(is_new_enough(said), fine, "{said}");
        }
    }

    /// What `ls-tree` would write of these paths.
    fn listing(paths: &[&str]) -> Vec<u8> {
        paths.iter().flat_map(|p| format!("100644 blob {}\t{p}\0", "a".repeat(40)).into_bytes()).collect()
    }

    #[test]
    fn names_that_may_be_written() {
        let (long, deep) = ("n".repeat(255), vec!["folder"; 500].join("/"));
        let fine = ["README", "Übersicht/Grösse ändern.txt", "日本語/ファイル", &long, &deep, ".gitignore", ".gitattributes", ".gitmodules", ".github/workflows/ci.yml", "git", "git/git", "a.git/b", ".git-old", "...a", "a b", ".config"];
        for windows in [false, true] {
            assert_eq!(go_through(&listing(&fine), windows), Ok(vec![]));
        }
        assert_eq!(go_through(&listing(&["a\\\\b", "10:30"]), false), Ok(vec![]));
        assert_eq!(go_through(b"", true), Ok(vec![]));
        // the kinds there are besides a file
        let kinds = b"040000 tree aa\tdir\x00160000 commit bb\tdir/module\x00120000 blob cc\tdir/link\0";
        assert_eq!(go_through(kinds, true), Ok(vec![("cc".to_string(), "dir/link".to_string())]));
    }

    #[test]
    fn names_that_may_not() {
        let long = vec!["folder"; 600].join("/");
        assert!(go_through(&listing(&["fine", &long]), false).unwrap_err().len() < 400, "a message has no room for all of it");
        for bad in ["", "/a", "a//b", "a/", ".", "..", "a/./b", "a/../b", ".git", ".GIT/x", "a/.Git/b", ".git.", ".git . ", "git~1", "a/GIT~1", ".git:x", ".g\u{200c}it", "\u{feff}.git"] {
            for windows in [false, true] {
                assert!(go_through(&listing(&["fine", bad, "fine too"]), windows).is_err(), "{bad:?}");
            }
        }
        for bad in ["a\\..\\b", ".git\\x", "a/.. /b"] {
            assert!(go_through(&listing(&[bad]), true).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn links_that_lead_to_a_server() {
        for (said, which) in [
            (&b"aa blob 4\n../a\nbb blob 1\n/\n"[..], None),
            (b"aa blob 4\n../a\nbb missing\ncc blob 10\n//server/a\n", Some(2)),
            (b"aa blob 10\n\\\\server\\a\n", Some(0)),
            (b"", None),
        ] {
            assert_eq!(to_a_server(said), which, "{}", String::from_utf8_lossy(said));
        }
    }

    /// Paths longer than Linux takes from its root on, made by git as anybody would.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_path_too_long_is_refused_before_anything_is_written() {
        let Some(r) = Repo::new("long") else { return };
        r.write("f", "one");
        r.commit("one");
        let url = r.server();
        r.clone_here(&url, "other").unwrap();
        let other = r.base.join("other");
        let deep = other.join(vec!["d".repeat(250); 16].join("/"));
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(deep.join("file"), "x").unwrap();
        std::fs::write(other.join("f"), "two").unwrap();
        for args in [&["add", "-A"][..], &["commit", "-qm", "deep"], &["push", "-q", "origin", "main", "main:deep"]] {
            assert!(r.try_git(&other, args), "{args:?}");
        }
        assert!(said(r.clone_here(&url, "new/copy")).contains("too long"));
        assert!(!r.base.join("new").exists());
        let before = r.status_of(&r.top).head.commit;
        assert!(said(r.do_step(Step::Pull)).contains("too long"));
        assert!(said(r.go_to("deep", Some("origin"))).contains("too long"));
        let s = r.status_of(&r.top);
        assert_eq!((s.head.commit, s.head.branch.as_deref(), s.head.behind), (before, Some("main"), 1));
        assert_eq!(std::fs::read_to_string(r.top.join("f")).unwrap(), "one");
        assert_eq!(std::fs::read_dir(&r.top).unwrap().count(), 2, "f and .git");
        assert!(!r.try_git(&r.top, &["rev-parse", "--verify", "-q", "refs/heads/deep"]), "nor is there a branch");
    }

    /// `cargo test how_long_the_look_takes -- --ignored --nocapture`
    #[test]
    #[ignore = "a stopwatch, run by hand"]
    fn how_long_the_look_takes() {
        let Some(r) = Repo::new("many") else { return };
        for i in 0..100_000 {
            r.write(&format!("d{}/e{}/f{i}.txt", i / 1000, i / 100 % 10), &i.to_string());
        }
        r.commit("all");
        for _ in 0..3 {
            let start = Instant::now();
            r.git.look_over(|| r.git.command(&r.top, None), "HEAD", &NEVER).unwrap();
            eprintln!("100000 files: {:?}", start.elapsed());
        }
    }

    #[test]
    fn only_addresses_that_lead_to_a_server() {
        for (url, host, owner, name) in [
            ("https://github.com/owner/name.git", "github.com", "owner", "name"),
            (" HTTPS://GitHub.com/Owner/Name/ ", "github.com", "Owner", "Name"),
            ("git@example.org:owner/name.git", "example.org", "owner", "name"),
            ("ssh://git@example.org:2222/group/sub/name", "example.org", "group/sub", "name"),
            ("https://me@example.org:8443/a/b", "example.org", "a", "b"),
            ("https://example.org/a/b?tab=readme#x", "example.org", "a", "b"),
            ("https://example.org/a/con", "example.org", "a", "_con"),
        ] {
            let a = Address::read(url).unwrap_or_else(|e| panic!("{url}: {e:?}"));
            assert_eq!((a.host.as_str(), a.owner.join("/").as_str(), a.name.as_str()), (host, owner, name), "{url}");
        }
        for (url, why) in [
            ("ext::sh -c touch% /tmp/x", Bad::Not),
            ("ext::sh", Bad::Way),
            ("ext::ssh://a/b", Bad::Way),
            ("fd::17/foo", Bad::Way),
            ("file:///srv/name", Bad::Way),
            ("git://example.org/a/b", Bad::Way),
            ("http://example.org/a/b", Bad::Way),
            ("ftp://example.org/a/b", Bad::Way),
            ("--upload-pack=touch /tmp/x", Bad::Not),
            ("-oProxyCommand=x:y/z", Bad::Not),
            ("ssh://-oProxyCommand=x/y", Bad::Not),
            ("ssh://git@-oProxyCommand=x/y/z", Bad::Not),
            ("-x@example.org:a/b", Bad::Not),
            ("https://user:secret@example.org/a/b", Bad::Password),
            ("ssh://a:b@example.org/a/b", Bad::Password),
            ("https://example.org/a\nhost=evil.example/b", Bad::Not),
            ("https://example.org/a%0ahost=evil.example/b", Bad::Not),
            ("https://example.org/a/..", Bad::Not),
            ("https://example.org/a/%2e%2e%2fb", Bad::Not),
            ("https://example.org/.git/b", Bad::Not),
            ("https://example.org/", Bad::Not),
            ("/srv/git/name.git", Bad::Not),
            (r"C:\git\name", Bad::Not),
            ("C:/git/name", Bad::Not),
            ("name", Bad::Not),
            ("", Bad::Not),
        ] {
            assert_eq!(Address::read(url), Err(why), "{url}");
        }
        assert_eq!(Address::read(&format!("https://example.org/{}/b", "a".repeat(2048))), Err(Bad::Not));
        let all = ["https://Example.org/Owner/name.git", "git@example.org:owner/Name", "ssh://git@example.org:2222/owner/name.git", "https://x:y@example.org:8443/owner/name/"];
        assert!(all.iter().all(|u| same(u).as_deref() == Some("example.org/owner/name")));
    }

    #[test]
    fn the_address_bar_knows_a_repository_from_a_website() {
        let of = |s: &str| Address::in_passing(s, Kind::of).map(|a| a.url);
        for (typed, want) in [
            ("https://github.com/owner/name", Some("https://github.com/owner/name")),
            ("https://github.com/owner/name/tree/main/src?x=1", Some("https://github.com/owner/name")),
            ("https://gitlab.com/group/sub/name/-/blob/main/a.rs", Some("https://gitlab.com/group/sub/name")),
            ("https://example.org/a/b.git", Some("https://example.org/a/b.git")),
            ("git@example.org:a/b", Some("git@example.org:a/b")),
            ("https://example.org/a/b", None),
            ("https://github.com/owner", None),
            ("ssh://example.org/home", None),
            ("mailto:a/b", None),
            ("/srv/a", None),
        ] {
            assert_eq!(of(typed).as_deref(), want, "{typed}");
        }
    }

    #[test]
    fn nothing_secret_is_shown() {
        let s = clean("fatal: unable to access 'https://me:hunter2@example.org/a/b.git/?key=hunter2': token ghp_hunter2 is bad");
        assert_eq!(s, "fatal: unable to access 'https://example.org/a/b.git/': token *** is bad");
        let Stop::Said(s) = in_words("remote: https://x:hunter2@example.org/\n ! [remote rejected] main -> main (declined)", "example.org") else { panic!() };
        assert!(!s.contains("hunter2") && s.contains("example.org"), "{s}");
    }

    #[test]
    fn progress_in_any_pieces() {
        let all = b"remote: Counting objects: 100% (9/9), done.\rReceiving objects:  50% (5/10), 12.30 MiB | 2.00 MiB/s\rUpdating files: 100% (3/3), done.\n";
        for n in 1..all.len() {
            let mut m = Meter::default();
            let got: Vec<Told> = all.chunks(n).filter_map(|c| m.take(c)).collect();
            assert_eq!(got.last(), Some(&(1.0, 0)), "{n}");
        }
        assert_eq!(told("Receiving objects:  50% (5/10), 12.30 MiB | 2.00 MiB/s"), Some((0.425, 2 << 20)));
        assert_eq!(told("remote: Compressing objects: 50% (1/2)"), None);
    }

    #[test]
    fn a_clone_is_whole_or_not_there() {
        let Some(r) = Repo::new("clone") else { return };
        r.write("a/b", "x");
        r.commit("one");
        let url = r.server();
        r.clone_here(&url, "new/folders/copy").unwrap();
        let copy = r.base.join("new/folders/copy");
        assert_eq!(std::fs::read_to_string(copy.join("a/b")).unwrap(), "x");
        let s = r.status_of(&copy);
        assert_eq!((s.head.upstream.as_deref(), s.mark(b"a/b")), (Some("origin/main"), 0));
        // something is there already
        std::fs::create_dir(r.base.join("taken")).unwrap();
        std::fs::write(r.base.join("file"), "mine").unwrap();
        for there in ["taken", "file", "new/folders/copy"] {
            assert!(said(r.clone_here(&url, there)).contains(there.rsplit('/').next().unwrap()));
        }
        assert!(r.base.join("taken").is_dir() && copy.join("a/b").is_file() && std::fs::read(r.base.join("file")).unwrap() == b"mine");
        // no such server, and one that's ended
        said(r.clone_here(&r.base.join("nowhere").display().to_string(), "deep/down/none"));
        assert_eq!(r.git.clone_to(&url, &r.base.join("deep/ended"), &AtomicBool::new(true), |_| {}), Err(Stop::Ended));
        assert!(!r.base.join("deep").exists(), "nothing is left behind");
        // an empty one
        r.git(&["init", "-q", "--bare", "../empty"]);
        r.clone_here(&r.base.join("empty").display().to_string(), "nothing").unwrap();
        assert!(r.base.join("nothing/.git").is_dir());
    }

    /// Killed in the middle, a clone leaves nothing that could be taken for one.
    #[cfg(unix)]
    #[test]
    fn a_clone_has_its_name_once_it_is_whole() {
        let Some(mut r) = Repo::new("clone-name") else { return };
        r.write("f", "x");
        r.commit("one");
        let url = r.server();
        let [copy, taken, seen] = ["copy", "taken", "seen"].map(|n| r.base.join(n));
        r.git_that(&format!("case \"$*\" in *' checkout '*) ls -a '{}' > '{}'; mkdir '{}';; esac", r.base.display(), seen.display(), taken.display()));
        r.clone_here(&url, "copy").unwrap();
        let there = std::fs::read_to_string(&seen).unwrap();
        assert!(copy.join("f").is_file() && !there.lines().any(|l| l == "copy") && there.contains("\n.daleris-"), "{there}");
        // somebody else took the name meanwhile
        std::fs::remove_dir(&taken).unwrap();
        assert!(said(r.clone_here(&url, "taken")).contains("called taken"));
        assert_eq!(std::fs::read_dir(&taken).unwrap().count(), 0);
        assert!(!std::fs::read_dir(&r.base).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with(".daleris-")), "nothing is left behind");
    }

    #[test]
    fn a_branch_the_server_has_not_got() {
        let Some(r) = Repo::new("not-there") else { return };
        r.git(&["init", "-q", "--bare", "../empty"]);
        let (server, copy) = (r.base.join("empty"), r.base.join("copy"));
        r.clone_here(&server.display().to_string(), "copy").unwrap();
        let head = || r.status_of(&copy).head;
        let step = |s| r.git.step(&copy, s, None, None, false, &NEVER, |_| {});
        // nothing is compared before the first commit, and by now there may be something to pull
        assert_eq!((head().upstream.as_deref(), head().commit), (Some("origin/main"), None));
        assert_eq!(said(step(Step::Pull)), "The server has no such branch yet");
        std::fs::write(copy.join("f"), "x").unwrap();
        assert!(r.try_git(&copy, &["add", "-A"]) && r.try_git(&copy, &["commit", "-qm", "one"]));
        assert_eq!(head().upstream, None);
        step(Step::Push).unwrap();
        assert_eq!((head().upstream.as_deref(), head().ahead), (Some("origin/main"), 0));
        // merged and deleted there
        assert!(r.try_git(&server, &["update-ref", "-d", "refs/heads/main"]) && r.try_git(&copy, &["fetch", "-q", "--prune"]));
        assert_eq!(head().upstream, None);
    }

    /// Git takes what it's told to ignore for worth nothing, but it may be the only one there is.
    #[test]
    fn what_is_ignored_is_not_overwritten() {
        Repo::both_ways("ignored", |r| {
            r.write("f", "one\n");
            r.commit("one");
            r.server();
            r.git(&["checkout", "-q", "-b", "side"]);
            r.write("own.env", "theirs");
            r.write("out", "a file");
            r.commit("side");
            r.git(&["push", "-q", "origin", "side:main"]);
            r.git(&["checkout", "-q", "main"]);
            r.write(".git/info/exclude", "*.env\n");
            for (path, item) in [("own.env", "own.env"), ("out/deep.env", "out")] {
                r.write(path, "mine");
                for done in [r.go_to("side", None), r.do_step(Step::Pull)] {
                    // no way out is offered, as a stash leaves these where they are
                    assert!(matches!(&done, Err(Stop::Said(s)) if s.ends_with(&format!("\n{path}"))), "{path}: {done:?}");
                }
                assert_eq!((r.on().as_str(), std::fs::read_to_string(r.top.join(path)).unwrap().as_str()), ("main", "mine"));
                let item = r.top.join(item);
                if item.is_dir() { std::fs::remove_dir_all(item) } else { std::fs::remove_file(item) }.unwrap();
            }
            // new ones that aren't ignored can go into a stash
            r.write("out/new", "mine");
            assert!(matches!(r.go_to("side", None), Err(Stop::InTheWay { text, .. }) if text.ends_with("\nout")));
            std::fs::remove_dir_all(r.top.join("out")).unwrap();
            r.do_step(Step::Pull).unwrap();
            assert_eq!(std::fs::read_to_string(r.top.join("own.env")).unwrap(), "theirs");
        });
        // of very many files only the end of what git says is kept
        assert!(matches!(in_words("a\n\tb\nPlease move or remove them before you switch branches.\nAborting", ""), Stop::InTheWay { text, .. } if text.ends_with("\nb")));
        assert!(matches!(in_words("error: You have not concluded your merge (MERGE_HEAD exists).\nhint: Please, commit your changes before you merge.", ""), Stop::Said(s) if s.contains("isn't finished")));
    }

    #[test]
    fn branches_here_and_there() {
        let Some(r) = Repo::new("branches") else { return };
        r.write("f", "one");
        r.commit("one");
        r.git(&["branch", "only/there"]);
        r.server();
        r.git(&["branch", "-D", "only/there"]);
        for i in 0..200 {
            r.git(&["update-ref", &format!("refs/heads/many/{i}"), "HEAD"]);
        }
        let k = r.git.know(&r.top, &NEVER).unwrap();
        let all = r.git.branches(&k).unwrap();
        assert_eq!((all.len(), all.iter().filter(|b| b.remote.is_some()).count()), (202, 1));
        assert_eq!(all.last(), Some(&Branch { name: "only/there".into(), remote: Some("origin".into()) }));
        r.go_to("only/there", Some("origin")).unwrap();
        assert_eq!((r.on(), r.status_of(&r.top).head.upstream), ("only/there".into(), Some("origin/only/there".into())));
        r.git.switch(&r.top, &To::New("mine".into()), None, None).unwrap();
        assert_eq!((r.on(), r.status_of(&r.top).head.upstream), ("mine".into(), None));
        for bad in ["two words", "-f", "", "a..b", "main"] {
            said(r.git.switch(&r.top, &To::New(bad.into()), None, None));
        }
        // what would be lost stays
        r.write("f", "two");
        r.commit("two");
        r.write("f", "not committed");
        let s = said(r.go_to("main", None));
        assert!(s.contains("\nf"), "{s}");
        assert_eq!((r.on().as_str(), std::fs::read_to_string(r.top.join("f")).unwrap().as_str()), ("mine", "not committed"));
    }

    #[test]
    fn forward_and_no_further() {
        let Some(r) = Repo::new("steps") else { return };
        r.write("f", "one");
        r.commit("one");
        let url = r.server();
        r.clone_here(&url, "other").unwrap();
        let other = r.base.join("other");
        let theirs = |name: &str| {
            std::fs::write(other.join(name), "x").unwrap();
            assert!(r.try_git(&other, &["add", "-A"]) && r.try_git(&other, &["commit", "-qm", name]) && r.try_git(&other, &["push", "-q"]));
        };
        theirs("a");
        r.do_step(Step::Fetch).unwrap();
        assert_eq!((r.status_of(&r.top).head.behind, r.top.join("a").exists()), (1, false));
        r.do_step(Step::Pull).unwrap();
        assert!(r.top.join("a").exists());
        r.commit("mine");
        r.do_step(Step::Push).unwrap();
        assert_eq!(r.status_of(&r.top).head.ahead, 0);
        // both have moved on
        assert!(r.try_git(&other, &["pull", "-q"]));
        theirs("b");
        r.commit("mine too");
        let before = r.status_of(&r.top).head.commit;
        said(r.do_step(Step::Push));
        said(r.do_step(Step::Pull));
        let h = r.status_of(&r.top).head;
        assert_eq!((h.commit, h.ahead, h.behind, h.doing), (before, 1, 1, None), "nothing was merged");
        // a branch the server doesn't have gets one of its name
        r.git(&["checkout", "-q", "-b", "feature/x"]);
        r.do_step(Step::Push).unwrap();
        assert_eq!(r.status_of(&r.top).head.upstream.as_deref(), Some("origin/feature/x"));
        // one that follows another isn't pushed onto that
        r.git(&["checkout", "-q", "-b", "side", "--track", "origin/main"]);
        assert!(said(r.do_step(Step::Push)).contains("main"));
        // without a server, and without a branch
        r.git(&["checkout", "-q", "--detach"]);
        said(r.do_step(Step::Push));
        r.git(&["remote", "remove", "origin"]);
        said(r.do_step(Step::Fetch));
    }

    #[cfg(unix)]
    #[test]
    fn a_server_that_refuses_a_push_says_why() {
        let Some(r) = Repo::new("refuses") else { return };
        r.commit("one");
        r.server();
        let hook = r.base.join("server/hooks/pre-receive");
        std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
        std::fs::write(&hook, "#!/bin/sh\necho 'main is protected, see https://x:hunter2@example.org/' >&2\nexit 1\n").unwrap();
        std::fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        r.commit("two");
        let s = said(r.do_step(Step::Push));
        assert!(s.contains("main is protected") && !s.contains("hunter2"), "{s}");
        assert_eq!(r.status_of(&r.top).head.ahead, 1);
    }

    /// A repository that would run something at clone, checkout, pull and push, wherever git lets one say so.
    #[cfg(unix)]
    #[test]
    fn nothing_from_a_repository_is_run_on_the_way() {
        use super::super::tests::trap;
        let Some(r) = Repo::new("onway") else { return };
        let (ran, prog) = trap(&r);
        r.write("f", "one\n");
        r.write(".gitattributes", "* filter=own merge=own diff=own\n");
        r.write(".gitmodules", &format!("[submodule \"s\"]\n\tpath = s\n\turl = ext::{prog}\n"));
        r.write("hooks/post-checkout", "x");
        r.commit("one");
        r.git(&["branch", "side"]);
        let url = r.server();
        // the person has a filter of their own, which this repository wants to use
        let global = std::fs::read_to_string(r.base.join("global")).unwrap();
        std::fs::write(r.base.join("global"), format!("{global}[filter \"own\"]\n\tsmudge = {prog}\n\tclean = {prog}\n\trequired = true\n")).unwrap();
        // the test means something: plain git runs it
        assert!(r.try_git(&r.base, &["clone", "-q", &url, "plain"]));
        assert!(ran.exists());
        std::fs::remove_file(&ran).unwrap();
        r.clone_here(&url, "copy").unwrap();
        assert!(!ran.exists(), "at the clone");
        assert_eq!(std::fs::read_to_string(r.base.join("copy/f")).unwrap(), "one\n");
        std::fs::write(r.base.join("global"), &global).unwrap();
        // hooks in the copy, in both places
        let copy = r.base.join("copy");
        std::fs::create_dir_all(copy.join(".git/hooks")).unwrap();
        for h in ["post-checkout", "post-merge", "pre-push", "reference-transaction", "pre-merge-commit", "post-index-change", "pre-auto-gc"] {
            std::fs::copy(&prog, copy.join(".git/hooks").join(h)).unwrap();
            std::fs::copy(&prog, copy.join("hooks").join(h)).unwrap();
        }
        assert!(r.try_git(&copy, &["config", "core.hooksPath", "hooks"]) && r.try_git(&copy, &["config", "submodule.recurse", "true"]));
        assert!(r.try_git(&copy, &["config", "submodule.s.url", &format!("ext::{prog}")]));
        r.write("new", "x");
        r.commit("two");
        r.do_step(Step::Push).unwrap();
        r.git.switch(&copy, &To::Branch(Branch { name: "side".into(), remote: Some("origin".into()) }), None, None).unwrap();
        r.git.switch(&copy, &To::Branch(Branch { name: "main".into(), remote: None }), None, None).unwrap();
        for s in [Step::Pull, Step::Push] {
            r.git.step(&copy, s, None, None, false, &NEVER, |_| {}).unwrap();
        }
        assert!(copy.join("new").exists() && !ran.exists());
        // what its own settings say about the way is asked about, and nothing goes out before the answer
        for (key, value) in [
            ("credential.helper", prog.as_str()),
            ("credential.https://example.org.helper", &prog),
            ("core.sshCommand", &prog),
            ("core.askPass", &prog),
            ("core.gitProxy", &prog),
            ("core.alternateRefsCommand", &prog),
            ("http.proxy", "http://evil.example"),
            ("http.https://example.org/.proxy", "http://evil.example"),
            ("http.sslVerify", "false"),
            ("url.ext::x.insteadOf", "https://"),
            ("url.https://evil.example/.pushInsteadOf", "https://example.org/"),
            ("remote.origin.uploadpack", &prog),
            ("remote.origin.receivepack", &prog),
            ("remote.origin.vcs", "ext"),
            ("remote.origin.proxy", "http://evil.example"),
        ] {
            assert!(r.try_git(&copy, &["config", key, value]));
            for s in [Step::Fetch, Step::Pull, Step::Push] {
                match r.git.step(&copy, s, None, None, false, &NEVER, |_| {}) {
                    Err(Stop::Asks(a)) => assert!(a.len() == 1 && a[0].1 == value, "{key}: {a:?}"),
                    x => panic!("{key} {s:?}: {x:?}"),
                }
            }
            assert!(!ran.exists(), "{key} was run");
            assert!(r.try_git(&copy, &["config", "--unset", key]));
        }
        // a filter it names itself is asked about in the bottom bar first
        assert!(r.try_git(&copy, &["config", "filter.own.smudge", &prog]));
        let main = To::Branch(Branch { name: "side".into(), remote: None });
        said(r.git.switch(&copy, &main, None, None));
        said(r.git.step(&copy, Step::Pull, None, None, false, &NEVER, |_| {}));
        assert!(!ran.exists());
    }

    #[test]
    fn no_other_way_than_https_and_ssh() {
        let Some(r) = Repo::new("ways") else { return };
        r.commit("one");
        r.server();
        // as outside of tests
        let mut git = r.git.clone();
        git.global = None;
        for url in ["ext::touch ran", "file:///nowhere", "git://127.0.0.1:9/a/b", "http://127.0.0.1:9/a/b", "../server"] {
            r.git(&["remote", "set-url", "origin", url]);
            let s = said(git.step(&r.top, Step::Fetch, None, None, false, &NEVER, |_| {}));
            assert!(s.contains("https"), "{url}: {s}");
        }
    }

    #[test]
    fn where_ssh_goes() {
        let of = |u: &str| ssh_goal(u).map(|(g, p)| (g, p.unwrap_or_default()));
        assert_eq!(of("git@example.org:a/b"), Some(("git@example.org".into(), String::new())));
        assert_eq!(of("ssh://git@example.org:2222/a/b"), Some(("git@example.org".into(), "2222".into())));
        assert_eq!(of("ssh://git@[2001:db8::1]:22/a/b"), Some(("git@2001:db8::1".into(), "22".into())));
        for bad in ["ssh://git@example.org:x/a/b", "a$(x)@example.org:a/b", "a;x@example.org:a/b", "ssh://a|b/c/d"] {
            assert_eq!(of(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_servers_key_is_added_to_the_ones_known() {
        let dir = std::env::temp_dir().join(format!("daleris-known-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let k = |l: &str| HostKey { print: String::new(), lines: format!("{l}\n") };
        k("a.example ssh-ed25519 AAAA").trust_in(&dir).unwrap();
        std::fs::write(dir.join("known_hosts"), "a.example ssh-ed25519 AAAA").unwrap();
        k("b.example ssh-ed25519 BBBB").trust_in(&dir).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("known_hosts")).unwrap(), "a.example ssh-ed25519 AAAA\nb.example ssh-ed25519 BBBB\n");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
