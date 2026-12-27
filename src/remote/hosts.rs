//! Which SFTP servers are the ones they say: by the keys in `~/.ssh/known_hosts` and the list for everybody on this PC,
//! which ssh keeps, and in a list of Daleris's own in the same form, which is the only one written to.

use std::io::Write;
use std::path::{Path, PathBuf};

use russh::keys::{HashAlg, PublicKey};

use super::Trouble;

/// The list whoever runs this PC has for everybody on it.
fn for_all() -> Option<PathBuf> {
    if cfg!(windows) { std::env::var_os("ProgramData").map(|d| PathBuf::from(d).join("ssh").join("ssh_known_hosts")) } else { Some("/etc/ssh/ssh_known_hosts".into()) }
}

/// All lists, Daleris's own first.
fn lists() -> Vec<PathBuf> {
    let own = crate::util::config_dir().map(|d| d.join("known_hosts"));
    own.into_iter().chain(std::env::home_dir().map(|h| h.join(".ssh").join("known_hosts"))).chain(for_all()).collect()
}

/// A line of a list that's about a server.
struct Known {
    file: PathBuf,
    key: PublicKey,
    /// nobody may trust this key any more
    revoked: bool,
}

fn is_blank(b: &u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r')
}

fn words(line: &[u8]) -> impl Iterator<Item = &[u8]> {
    line.split(is_blank).filter(|w| !w.is_empty())
}

/// `*` stands for anything and `?` for one letter, as ssh has it. Upper and lower case are the same.
fn matches(pattern: &[u8], name: &[u8]) -> bool {
    match (pattern.split_first(), name.split_first()) {
        (None, None) => true,
        (Some((b'*', rest)), _) => (0..=name.len()).any(|i| matches(rest, &name[i..])),
        (Some((p, rest)), Some((n, more))) => (*p == b'?' || p.eq_ignore_ascii_case(n)) && matches(rest, more),
        _ => false,
    }
}

/// Whether a line's first word is about this server: names and patterns with commas between them, of which one with a
/// `!` rules the whole line out, or a name that's hashed.
fn about(names: &[u8], name: &[u8]) -> bool {
    if let Some(hashed) = names.strip_prefix(b"|1|") {
        use aws_lc_rs::hmac::{HMAC_SHA1_FOR_LEGACY_USE_ONLY, Key, verify};
        let plain = |b: &[u8]| data_encoding::BASE64.decode(b).ok();
        let mut parts = hashed.splitn(2, |b| *b == b'|').map(plain);
        let (Some(Some(salt)), Some(Some(sum))) = (parts.next(), parts.next()) else { return false };
        return verify(&Key::new(HMAC_SHA1_FOR_LEGACY_USE_ONLY, &salt), name, &sum).is_ok();
    }
    let mut hit = false;
    for p in names.split(|b| *b == b',').filter(|p| !p.is_empty()).map(|p| &p[..p.len().min(1024)]) {
        match p.strip_prefix(b"!") {
            Some(p) if matches(p, name) => return false,
            Some(_) => {}
            None => hit |= matches(p, name),
        }
    }
    hit
}

/// What the lists say about a server. A line that can't be read is passed over, whatever it is, and says nothing about the
/// others. A list of the person's own that's there and can't be read is an error: nobody knows then whether the server is
/// known. The one for everybody is up to whoever runs this PC, and some let nobody read it: ssh goes on without it too.
fn known(host: &str, port: u16, lists: &[PathBuf]) -> Result<Vec<Known>, Trouble> {
    let name = if port == 22 { host.to_string() } else { format!("[{host}]:{port}") };
    let mut all = Vec::new();
    for file in lists {
        let text = match std::fs::read(file) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) if file.file_name().is_some_and(|n| n == "ssh_known_hosts") => {
                log::warn!("{} can't be read: {e}", file.display());
                continue;
            }
            Err(e) => return Err(Trouble::HostList { file: file.clone(), why: e.to_string() }),
        };
        for line in text.split(|b| *b == b'\n') {
            let mut words = words(line).peekable();
            let mark = words.next_if(|w| w.starts_with(b"@"));
            // the other mark there is says who may vouch for servers, which Daleris doesn't ask for
            if mark.is_some_and(|m| m != b"@revoked") {
                continue;
            }
            let (Some(names), Some(_kind), Some(key)) = (words.next(), words.next(), words.next()) else { continue };
            if names.starts_with(b"#") || !about(names, name.as_bytes()) {
                continue;
            }
            if let Some(key) = std::str::from_utf8(key).ok().and_then(|k| russh::keys::parse_public_key_base64(k).ok()) {
                all.push(Known { file: file.clone(), key, revoked: mark.is_some() });
            }
        }
    }
    Ok(all)
}

/// The kinds of key this server is known by, so it's asked for one of those first: another kind would look like a new
/// server.
pub fn kinds(host: &str, port: u16) -> Vec<russh::keys::Algorithm> {
    known(host, port, &lists()).unwrap_or_default().into_iter().filter(|k| !k.revoked).map(|k| k.key.algorithm()).collect()
}

/// Whether the server with this key may be talked to.
pub fn check(host: &str, port: u16, key: &PublicKey) -> Result<(), Trouble> {
    check_in(host, port, key, &lists())
}

fn check_in(host: &str, port: u16, key: &PublicKey, lists: &[PathBuf]) -> Result<(), Trouble> {
    let known = known(host, port, lists)?;
    let print = key.fingerprint(HashAlg::Sha256).to_string();
    let same = |k: &&Known| k.key.key_data() == key.key_data();
    if let Some(k) = known.iter().filter(same).find(|k| k.revoked) {
        return Err(Trouble::Revoked { print, file: k.file.clone() });
    }
    if known.iter().any(|k| same(&k)) {
        return Ok(());
    }
    match known.iter().find(|k| !k.revoked) {
        // whatever kind of key it is: a server that shows a new kind instead of the known one is no more to be trusted
        Some(k) => Err(Trouble::OtherHost { print, file: k.file.clone() }),
        None => {
            let name = if port == 22 { host.to_string() } else { format!("[{host}]:{port}") };
            let line = key.to_openssh().map(|k| format!("{name} {k}")).unwrap_or_default();
            Err(Trouble::NewHost { print, line })
        }
    }
}

/// From now on this server is known by its key: `line` is the one `check` gave.
pub fn learn(line: &str) -> std::io::Result<()> {
    let file = lists().into_iter().next().ok_or(std::io::ErrorKind::NotFound)?;
    learn_in(line, &file)
}

/// As if no server had ever been let in here.
#[cfg(test)]
pub fn forget() {
    let _ = std::fs::remove_file(lists().remove(0));
}

fn learn_in(line: &str, file: &Path) -> std::io::Result<()> {
    if line.is_empty() || line.contains(['\n', '\r']) {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d)?;
    }
    // in one write, as another window can be writing too; an empty line does no harm
    std::fs::OpenOptions::new().append(true).create(true).open(file)?.write_all(format!("\n{line}\n").as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_changed_key_is_noticed_whatever_else_is_in_the_list() {
        let d = std::env::temp_dir().join(format!("daleris-hosts-odd-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let (a, b) = ("AAAAC3NzaC1lZDI1NTE5AAAAIJdD7y3aLq454yWBdwLWbieU1ebz9/cu7/QEXn9OIeZJ", "AAAAC3NzaC1lZDI1NTE5AAAAIA6rWI3G1sz07DnfFlrouTcysQlj2P+jpNSOEWD9OJ3X");
        let key = |s: &str| russh::keys::parse_public_key_base64(s).unwrap();
        let f = [d.join("k")];
        let says = |text: &[u8], show: &str| {
            std::fs::write(&f[0], text).unwrap();
            match check_in("example.org", 22, &key(show), &f) {
                Ok(()) => "in",
                Err(Trouble::OtherHost { .. }) => "other",
                Err(Trouble::Revoked { .. }) => "revoked",
                Err(Trouble::NewHost { .. }) => "new",
                Err(_) => "?",
            }
        };
        let line = format!("example.org ssh-ed25519 {a}\n");
        assert_eq!((says(line.as_bytes(), a), says(line.as_bytes(), b)), ("in", "other"));
        let latin = [line.as_bytes(), b"other ssh-ed25519 AAAA B\xfcro\n"].concat();
        assert_eq!((says(&latin, a), says(&latin, b)), ("in", "other"), "a comment in an old encoding");
        for text in [
            format!("{line}example.org ssh-rsa broken\nexample.org\n@what example.org ssh-ed25519 {b}\n"),
            format!("example.org\tssh-ed25519\t{a}\tme at home\r\n"),
            format!("  *.ORG ssh-ed25519 {a}\n"),
            format!("other,ex?mple.org,!no.example.org ssh-ed25519 {a}"),
        ] {
            assert_eq!((says(text.as_bytes(), a), says(text.as_bytes(), b)), ("in", "other"), "{text}");
        }
        assert_eq!(says(format!("*.org,!example.org ssh-ed25519 {a}\n#example.org ssh-ed25519 {a}\n").as_bytes(), b), "new", "not about this one");
        assert_eq!(says(format!("@revoked * ssh-ed25519 {a}\n{line}").as_bytes(), a), "revoked");
        assert_eq!(says(format!("@revoked example.org ssh-ed25519 {a}\n").as_bytes(), b), "new");
        // a list that's there and can't be read: a folder is one for everybody, whatever rights they have
        assert!(matches!(check_in("example.org", 22, &key(a), std::slice::from_ref(&d)), Err(Trouble::HostList { .. })));
        assert!(matches!(check_in("example.org", 22, &key(a), &[d.join("none")]), Err(Trouble::NewHost { .. })));
        // the one for everybody doesn't stand in the way
        let all = d.join("ssh").join("ssh_known_hosts");
        std::fs::create_dir_all(&all).unwrap();
        std::fs::write(&f[0], &line).unwrap();
        assert_eq!(all.file_name(), for_all().unwrap().file_name());
        assert_eq!(check_in("example.org", 22, &key(a), &[f[0].clone(), all]), Ok(()));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn the_list_for_everybody_counts_too() {
        assert!(lists().len() > 1 && lists().last() == for_all().as_ref());
        assert!(for_all().unwrap().ends_with("ssh/ssh_known_hosts"));
    }

    #[test]
    fn a_known_key_is_let_in_and_another_is_not() {
        let d = std::env::temp_dir().join(format!("daleris-hosts-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let key = |s: &str| russh::keys::parse_public_key_base64(s).unwrap();
        let a = key("AAAAC3NzaC1lZDI1NTE5AAAAIJdD7y3aLq454yWBdwLWbieU1ebz9/cu7/QEXn9OIeZJ");
        let b = key("AAAAC3NzaC1lZDI1NTE5AAAAIA6rWI3G1sz07DnfFlrouTcysQlj2P+jpNSOEWD9OJ3X");
        let lists = [d.join("own"), d.join("ssh")];
        let Err(Trouble::NewHost { print, line }) = check_in("example.org", 2222, &a, &lists) else { panic!("a new one is asked about") };
        assert!(print.starts_with("SHA256:"), "{print}");
        learn_in(&line, &lists[0]).unwrap();
        assert_eq!(check_in("example.org", 2222, &a, &lists), Ok(()));
        assert!(matches!(check_in("example.org", 2222, &b, &lists), Err(Trouble::OtherHost { .. })), "another key is refused");
        assert!(matches!(check_in("example.org", 22, &a, &lists), Err(Trouble::NewHost { .. })), "another port is another server");
        // one ssh knows, with its name hashed as Debian writes them
        std::fs::write(&lists[1], "|1|O33ESRMWPVkMYIwJ1Uw+n877jTo=|nuuC5vEqXlEZ/8BXQR7m619W6Ak= ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAILIG2T/B0l0gaqj3puu510tu9N1OkQ4znY3LYuEm5zCF\n").unwrap();
        let c = key("AAAAC3NzaC1lZDI1NTE5AAAAILIG2T/B0l0gaqj3puu510tu9N1OkQ4znY3LYuEm5zCF");
        assert_eq!(check_in("example.com", 22, &c, &lists), Ok(()));
        assert!(matches!(check_in("example.com", 22, &a, &lists), Err(Trouble::OtherHost { file, .. }) if file == lists[1]));
        assert!(learn_in("x\ny", &lists[0]).is_err());
        let _ = std::fs::remove_dir_all(d);
    }
}
