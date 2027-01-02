//! The Downloads tab: every download, how far it is, and what can be done with it; the dialog that adds one; their
//! progress for the bottom bar; and Settings > Downloads. What's asked for and how it stands is in `crate::download`,
//! and the process that does it reads and writes the same files.

use super::history_page::filetime;
use super::ops::{dialog_frame, file_name, time_left};
use super::settings_page::{self, button, small_btn};
use super::*;
use crate::download::{self, is_torrent, Go, Now, State, Want};
use crate::links::Offer;
use crate::torrent::{self, Details};

/// What the list shows, one kind at a time or all.
const KINDS: [(&str, &[State]); 5] = [
    (tx("Everything"), &[]),
    (tx("Under way"), &[State::Queued, State::Running, State::Checking]),
    (tx("Paused"), &[State::Paused]),
    (tx("Finished"), &[State::Done, State::Sharing]),
    (tx("Failed"), &[State::Failed]),
];

/// How long what was asked for here counts over what's read from the disk, where it may not have arrived yet.
const ASKED: Duration = Duration::from_secs(3);

/// Removing an unfinished download asks first once this much of it is there.
pub(super) const WORTH_ASKING: u64 = 1 << 20;

#[derive(Default)]
pub(super) struct DownloadsView {
    pub all: Vec<(Want, Now)>,
    asked: Vec<(Want, Instant)>,
    /// to the thread that writes down what's asked for, one after the other, so a pause never overtakes what came before
    writer: Option<Sender<Vec<Want>>>,
    kind: usize,
    /// the one that's selected, and which row that was
    at: Option<String>,
    at_row: usize,
    /// bring it into view
    scroll: bool,
    /// an unfinished one that's about to be removed, once the person says so
    sure: Option<String>,
    adding: Option<Adding>,
    choosing: Option<Choosing>,
    /// what the system was last told about magnet links and .torrent files
    linked: Option<bool>,
    /// the same for the browsers' extension
    browsers: Option<bool>,
}

/// The dialog that shows what's in a torrent, to choose from.
struct Choosing {
    want: Want,
    /// None until it's known, which takes a while for a magnet link
    what: Option<Details>,
    /// one for each file in it
    on: Vec<bool>,
    /// it's being read
    reading: bool,
    error: String,
}

/// The dialog that adds downloads.
struct Adding {
    /// one address a line
    urls: String,
    /// where to, when that's not where all go
    folder: Option<PathBuf>,
    name: String,
    sum: String,
    focus: bool,
    /// what's on the clipboard was asked for then, and may be an address
    clipboard: Option<Instant>,
}

/// What can be done with one.
#[derive(Clone, Copy)]
pub(super) enum Do {
    Open,
    ShowInFolder,
    /// pause it, go on with it, or try it again, whichever it can
    Toggle,
    CopyAddress,
    Remove,
    /// out of the list, and the file into the Recycle Bin
    Erase,
}

/// How a download stands, with what was just asked for: the process that does it takes a moment to say so.
pub(super) fn state(w: &Want, n: &Now) -> State {
    match (w.go, n.state) {
        (Go::Pause, State::Queued | State::Running) => State::Paused,
        (Go::Pause, State::Sharing) => State::Done,
        (Go::Run, State::Paused) => State::Queued,
        (Go::Run, State::Failed) if w.tries > n.tries => State::Queued,
        (_, s) => s,
    }
}

/// What it's called: the file, or until the server said, what the address looks like.
pub(super) fn title(w: &Want, n: &Now) -> String {
    if !n.file.as_os_str().is_empty() {
        return file_name(&n.file);
    }
    if !w.name.is_empty() {
        return w.name.clone();
    }
    if let Some(m) = torrent::magnet(&w.url) {
        return if m.name.is_empty() { tr("Torrent").into() } else { crate::fetch::clean_name(&m.name) };
    }
    let address = shown_address(&w.url);
    let path = address.split_once("://").and_then(|(_, a)| a.split_once('/')).map_or("", |a| a.1);
    match path.trim_end_matches('/').rsplit('/').next() {
        Some(last) if !last.is_empty() => unesc(last).to_string_lossy().into_owned(),
        _ => crate::history::site(&w.url).to_string(),
    }
}

/// An address without what may be secret in it: a name and password before the host, and the query.
fn shown_address(url: &str) -> String {
    let plain = url.split(['?', '#']).next().unwrap_or(url);
    let Some((scheme, rest)) = plain.split_once("://") else { return plain.to_string() };
    let (host, path) = rest.split_once('/').map_or((rest, None), |(h, p)| (h, Some(p)));
    let host = host.rsplit_once('@').map_or(host, |h| h.1);
    format!("{scheme}://{host}{}", path.map(|p| format!("/{p}")).unwrap_or_default())
}

/// Whether torrents are offered at all.
fn torrents_on() -> bool {
    !policy::current().no_torrents
}

/// Whether an address is that of a torrent, whose files can be chosen from.
fn has_files(url: &str) -> bool {
    torrents_on() && (torrent::leads_to_one(url) || !download::is_web(url))
}

/// What's in a .torrent file, with its bytes.
fn read_torrent(file: &Path) -> Option<(Vec<u8>, Details)> {
    use std::io::Read;
    let mut bytes = Vec::new();
    let f = crate::util::open_plain(file).ok()?;
    f.take(torrent::MOST_DETAILS as u64 + 1).read_to_end(&mut bytes).ok()?;
    let d = torrent::details(&bytes)?;
    Some((bytes, d))
}

/// One wanted for all that's in it.
fn whole_torrent((bytes, d): (Vec<u8>, Details)) -> (Want, Details) {
    (Want { id: download::new_id(), url: torrent::bare(&d.hash, &d.name), torrent: Some(Arc::new(bytes)), ..Default::default() }, d)
}

/// The path in what the desktop hands over, which can be written as an address.
fn local_path(s: &str) -> PathBuf {
    match s.strip_prefix("file://") {
        Some(p) => PathBuf::from(String::from_utf8_lossy(&crate::fetch::percent(p)).into_owned()),
        None => PathBuf::from(s),
    }
}

/// The addresses in a text that's nothing but addresses, each once.
fn addresses(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        if !download::is_web(word) && !(torrents_on() && download::is_address(word)) {
            return Vec::new();
        }
        if !out.iter().any(|a| a == word) {
            out.push(word.to_string());
        }
    }
    out
}

/// How much of it is there, from 0 to 1, when the server says how large it is.
pub(super) fn part(n: &Now) -> Option<f32> {
    (n.size > 0).then(|| (n.got as f64 / n.size as f64).clamp(0.0, 1.0) as f32)
}

/// The line under the name.
pub(super) fn detail(w: &Want, n: &Now) -> String {
    let torrent = is_torrent(w, n);
    // with how many others it's exchanged, in place of the one site others come from
    let others = || trn!(n.connections as usize, "connected to {n} other", "connected to {n} others");
    let site = if torrent { String::new() } else { crate::history::site(&w.url).to_string() };
    let got = if n.size > 0 { trf!("{done} of {total}", done = fmt_size(n.got), total = fmt_size(n.size)) } else { fmt_size(n.got) };
    let parts = match state(w, n) {
        State::Running => {
            // nothing to say until the server answers
            let mut v = if n.size > 0 || n.got > 0 { vec![got] } else { Vec::new() };
            if n.speed > 0 {
                v.push(format!("{}/s", fmt_size(n.speed)));
                let secs = n.size.saturating_sub(n.got) as f64 / n.speed as f64;
                // more than days is no time worth telling
                if n.size > 0 && secs < 100.0 * 3600.0 {
                    v.push(time_left(secs));
                }
            }
            v.push(if torrent { others() } else { site });
            v
        }
        s @ (State::Queued | State::Paused) => {
            let mut v = vec![if s == State::Paused { tr("Paused") } else { tr("Waiting") }.to_string()];
            if n.got > 0 {
                v.push(got);
            }
            v.push(site);
            v
        }
        State::Checking => vec![if torrent { tr("Checking what's there") } else if w.sum.is_empty() { tr("Checking with Microsoft Defender") } else { tr("Checking the checksum") }.to_string(), site],
        State::Sharing => vec![tr("Sharing").to_string(), fmt_size(n.size), others()],
        State::Done => {
            let mut v = vec![fmt_size(n.size.max(n.got)), site];
            match n.checked.as_str() {
                "ok" => v.push(tr("nothing found by Defender").into()),
                "no" => v.push(tr("not checked by Defender").into()),
                _ => {}
            }
            if n.ended > 0 {
                v.push(fmt_filetime(filetime(n.ended)));
            }
            v
        }
        State::Failed => vec![if n.error.is_empty() { tr("Failed").to_string() } else { n.error.clone() }],
    };
    parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(", ")
}

/// Whether it's in the list: not once it's to go, nor while it's only looked into.
pub(super) fn listed(w: &Want) -> bool {
    !matches!(w.go, Go::Remove | Go::Look)
}

/// Puts what's asked for into the list, over what it says there.
fn overlay(all: &mut Vec<(Want, Now)>, w: &Want) {
    match all.iter_mut().find(|d| d.0.id == w.id) {
        Some(d) => d.0 = w.clone(),
        None => all.insert(0, (w.clone(), Now::default())),
    }
}

/// Whether a checksum can be one: SHA-256 or SHA-512, as hexadecimal digits.
fn is_sum(s: &str) -> bool {
    matches!(s.len(), 64 | 128) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// A speed limit in KB/s from a number of MB/s as people write it, with a dot or a comma; nothing is no limit.
fn limit_from(text: &str) -> Option<u32> {
    let text = text.trim();
    if text.is_empty() {
        return Some(0);
    }
    let mb: f64 = text.replace(',', ".").parse().ok().filter(|v: &f64| v.is_finite() && *v >= 0.0)?;
    let kb = (mb * 1024.0).round().min(f64::from(MOST_LIMIT)) as u32;
    // a very low one is still a limit
    Some(if mb > 0.0 { kb.max(1) } else { 0 })
}

/// 100 GB/s, in KB/s: more than any line has.
pub(super) const MOST_LIMIT: u32 = 100 << 20;

fn limit_text(kb: u32) -> String {
    if kb == 0 {
        return String::new();
    }
    let v = format!("{:.3}", f64::from(kb) / 1024.0);
    v.trim_end_matches('0').trim_end_matches('.').replace('.', &crate::i18n::decimal().to_string())
}

/// Keeps every window's list at what's on the disk, for as long as the program runs. A look at the folder's time once a
/// second is all it takes while nothing is going on.
pub(super) fn follow(tx: Sender<Msg>, ctx: egui::Context) {
    let Some(dir) = download::list_dir() else { return };
    bg::spawn("downloads-list", move || {
        let (mut before, mut going) = (None, false);
        let mut seen_to: Option<Instant> = None;
        let mut takes = None;
        loop {
            // from when it's one somebody sees, this window takes what another start was given
            if takes.is_none() && !waits_for_win_e() {
                takes = crate::links::takes();
            }
            let now = std::fs::metadata(&dir).and_then(|m| m.modified()).ok();
            if going || now != before {
                before = now;
                let brought = if takes.is_some() { crate::links::handed() } else { Vec::new() };
                if !brought.is_empty() && tx.send(Msg::Then(Box::new(move |app| app.handed(brought)))).is_err() {
                    return;
                }
                // ponytail: reads all of them each time, two small files each. `download` could keep the finished ones
                // apart once lists of thousands turn up
                let list = download::list();
                going = crate::fetch::waiting(&list);
                // what was still going when the PC was switched off goes on
                if going && !waits_for_win_e() && seen_to.is_none_or(|t| t.elapsed() > Duration::from_secs(5)) {
                    seen_to = Some(Instant::now());
                    if let Err(e) = crate::fetch::see_to_it() {
                        log::warn!("downloads can't go on: {e}");
                    }
                }
                if tx.send(Msg::Then(Box::new(move |app| app.downloads.take(list)))).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
            std::thread::sleep(Duration::from_millis(if going { 400 } else { 1000 }));
        }
    });
}

impl DownloadsView {
    fn take(&mut self, mut list: Vec<(Want, Now)>) {
        self.asked.retain(|(_, at)| at.elapsed() < ASKED);
        for (w, _) in &self.asked {
            overlay(&mut list, w);
        }
        self.all = list;
    }

    /// The rows to show, by their place in `all`.
    fn shown(&self, query: &str) -> Vec<usize> {
        let words: Vec<String> = query.to_lowercase().split_whitespace().map(str::to_string).collect();
        let kinds = KINDS[self.kind].1;
        let fits = |(w, n): &(Want, Now)| {
            listed(w) && (kinds.is_empty() || kinds.contains(&state(w, n))) && {
                let about = if words.is_empty() { String::new() } else { format!("{}\n{}\n{}", title(w, n), shown_address(&w.url), n.file.display()).to_lowercase() };
                words.iter().all(|x| about.contains(x.as_str()))
            }
        };
        self.all.iter().enumerate().filter(|(_, d)| fits(d)).map(|(i, _)| i).collect()
    }

    pub fn count(&self) -> usize {
        self.all.iter().filter(|(w, _)| listed(w)).count()
    }

    fn any(&self, of: &[State]) -> bool {
        self.all.iter().any(|(w, n)| listed(w) && of.contains(&state(w, n)))
    }

    pub fn get(&self, id: &str) -> Option<&(Want, Now)> {
        self.all.iter().find(|d| d.0.id == id)
    }

    /// Chosen and in view once the page is shown, whatever was shown before.
    pub fn choose_row(&mut self, id: String) {
        (self.kind, self.at, self.scroll) = (0, Some(id), true);
    }

    pub fn dialog_open(&self) -> bool {
        self.adding.is_some() || self.choosing.is_some() || self.sure.is_some()
    }
}

impl App {
    /// Where downloads go unless they say otherwise.
    fn downloads_folder(&self) -> PathBuf {
        if !self.settings.downloads_folder.is_empty() {
            return PathBuf::from(&self.settings.downloads_folder);
        }
        // asked for in every frame, so found out once
        static THEIRS: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
        self.places.iter().find(|p| p.name == "Downloads").map_or_else(|| THEIRS.get_or_init(fsx::downloads_folder).clone(), |p| p.path.clone()) // i18n-ignore: a place name the code compares
    }

    /// Asks for downloads, or for a change to ones that are there. On screen at once, on the disk in a moment.
    fn want(&mut self, changes: Vec<Want>) {
        let v = &mut self.downloads;
        for w in &changes {
            overlay(&mut v.all, w);
            v.asked.retain(|a| a.0.id != w.id);
            v.asked.push((w.clone(), Instant::now()));
        }
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        let writer = v.writer.get_or_insert_with(|| {
            let (to, from) = channel::<Vec<Want>>();
            bg::spawn("downloads-write", move || {
                for changes in from {
                    if let Some(e) = changes.iter().filter_map(|w| download::put(w).err()).last() {
                        log::warn!("a download can't be written down: {e}");
                        let _ = tx.send(Msg::Then(Box::new(move |app| app.toast(trf!("Couldn't start it: {error}", error = e), true))));
                        ctx.request_repaint();
                    }
                }
            });
            to
        });
        let _ = writer.send(changes);
    }

    fn all_of(&mut self, of: &[State], change: impl Fn(&mut Want)) {
        let mut changes: Vec<Want> = self.downloads.all.iter().filter(|(w, n)| listed(w) && of.contains(&state(w, n))).map(|d| d.0.clone()).collect();
        changes.iter_mut().for_each(change);
        self.want(changes);
    }

    pub(super) fn download_do(&mut self, what: Do, id: &str) {
        let Some((mut w, n)) = self.downloads.get(id).cloned() else { return };
        let s = state(&w, &n);
        let whole = matches!(s, State::Done | State::Sharing);
        match what {
            Do::Open if whole => {
                let file = n.file.clone();
                self.away(&n.file.clone(), "look", move || file.exists(), move |app, there| {
                    if there && n.folder {
                        app.acts.push(Act::OpenAt(n.file, None));
                    } else if there {
                        app.acts.push(Act::Open(n.file));
                    } else {
                        app.toast(tr("The file isn't there any more. It was moved, renamed or deleted."), true);
                    }
                });
            }
            Do::Open => {}
            Do::ShowInFolder => {
                let done = whole;
                let dir = n.file.parent().filter(|p| !p.as_os_str().is_empty()).map(Path::to_path_buf).unwrap_or(if w.folder.as_os_str().is_empty() { self.downloads_folder() } else { w.folder });
                self.acts.push(Act::OpenAt(dir, done.then(|| file_name(&n.file))));
            }
            Do::Toggle => {
                match s {
                    State::Queued | State::Running | State::Sharing => w.go = Go::Pause,
                    State::Paused => w.go = Go::Run,
                    State::Failed => (w.go, w.tries) = (Go::Run, w.tries.max(n.tries) + 1),
                    State::Checking | State::Done => return,
                }
                self.want(vec![w]);
            }
            // a magnet link without its trackers, whose addresses can hold a key
            Do::CopyAddress => shell::clipboard_set_text(&torrent::magnet(&w.url).map_or(w.url, |m| torrent::bare(&m.hash, &m.name))),
            Do::Remove if !whole && n.got >= WORTH_ASKING => self.downloads.sure = Some(id.to_string()),
            Do::Remove | Do::Erase => {
                w.go = Go::Remove;
                self.want(vec![w]);
                if matches!(what, Do::Erase) && s == State::Done {
                    self.run_op(Op::Recycle, vec![n.file], None);
                }
            }
        }
    }

    // ------------------------------------------------------------------ the tab

    pub(super) fn downloads_ui(&mut self, ui: &mut Ui, t: &mut Tab) {
        self.downloads_offered(ui);
        egui::Frame::new().inner_margin(egui::Margin { left: 16, right: 4, top: 12, bottom: 0 }).show(ui, |ui| {
            self.downloads_bar(ui);
            ui.add_space(8.0);
            let shown = self.downloads.shown(t.query.trim());
            // the selected one went, so the one that took its place is it
            let v = &mut self.downloads;
            match shown.iter().position(|&i| Some(&v.all[i].0.id) == v.at.as_ref()) {
                Some(row) => v.at_row = row,
                None if v.at.is_some() => {
                    v.at_row = v.at_row.min(shown.len().saturating_sub(1));
                    v.at = shown.get(v.at_row).map(|&i| v.all[i].0.id.clone());
                }
                None => {}
            }
            self.downloads_keys(ui, &shown);
            if shown.is_empty() {
                let text = if self.downloads.count() == 0 { tr("No downloads yet.") } else { tr("No download like that.") };
                let r = ui.available_rect_before_wrap();
                ui.painter().text(pos2(r.center().x, r.top() + 60.0), Align2::CENTER_CENTER, text, FontId::proportional(13.5), DIM());
                return;
            }
            self.downloads_list(ui, &shown);
        });
    }

    /// Addresses pasted here, or dropped, open the dialog with them.
    fn downloads_offered(&mut self, ui: &Ui) {
        if self.op_dialog_open() {
            return;
        }
        if !ui.ctx().egui_wants_keyboard_input() {
            let pasted = ui.input(|i| i.events.iter().find_map(|e| if let egui::Event::Paste(t) = e { Some(addresses(t)) } else { None }));
            if let Some(urls) = pasted.filter(|u| !u.is_empty()) {
                return self.add_download(Some(urls));
            }
        }
        #[cfg(windows)]
        if let Some(urls) = shell::take_link().map(|t| addresses(&t)).filter(|u| !u.is_empty()) {
            return self.add_download(Some(urls));
        }
        if torrents_on() {
            let files: Vec<PathBuf> = ui.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("torrent"))).collect());
            if !files.is_empty() {
                return self.add_torrent_files(files, None, String::new());
            }
        }
        // a link that was saved as a file, as browsers and desktops do
        let links: Vec<PathBuf> = ui.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("url") || x.eq_ignore_ascii_case("desktop"))).collect());
        if !links.is_empty() {
            let read = move || {
                let line = |p: &PathBuf| {
                    // a few lines of text, whatever it's called
                    let small = std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() < 64 << 10);
                    let bytes = small.then(|| std::fs::read(p).ok()).flatten()?;
                    let text = String::from_utf8_lossy(&bytes).into_owned();
                    text.lines().find_map(|l| l.trim().strip_prefix("URL=")).map(str::to_string)
                };
                addresses(&links.iter().filter_map(line).collect::<Vec<_>>().join("\n"))
            };
            self.aside("dropped-links", read, |app, urls| {
                if !urls.is_empty() {
                    app.add_download(Some(urls));
                }
            });
        }
    }

    /// What's for all of them, and which are shown.
    fn downloads_bar(&mut self, ui: &mut Ui) {
        const FILTER: f32 = 150.0;
        let going = [State::Queued, State::Running];
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            // as far from the edge as the rows under it
            let room = ui.available_width() - 12.0;
            let of_all = [(I_PAUSE, tr("Pause all"), self.downloads.any(&going)), (I_PLAY, tr("Continue all"), self.downloads.any(&[State::Paused])), (I_CLEAR, tr("Clear finished"), self.downloads.any(&[State::Done]))];
            let words = |label: &str| text_w(ui, label, 13.5) + 48.0;
            // with too little room, all but the first are their icons alone
            let whole = words(tr("Add link")) + of_all.iter().map(|b| words(b.1)).sum::<f32>() + FILTER < room;
            if button(ui, Some(I_ADD), tr("Add link"), true).clicked() {
                self.add_download(None);
            }
            let mut clicked = None;
            for (k, (glyph, label, on)) in of_all.into_iter().enumerate() {
                let b = if whole { button(ui, Some(glyph), label, on) } else { icon_button(ui, glyph, label, on) };
                if b.clicked() {
                    clicked = Some(k);
                }
            }
            match clicked {
                Some(0) => self.all_of(&going, |w| w.go = Go::Pause),
                Some(1) => self.all_of(&[State::Paused], |w| w.go = Go::Run),
                Some(_) => self.all_of(&[State::Done], |w| w.go = Go::Remove),
                None => {}
            }
            ui.add_space((ui.available_width() - 12.0 - FILTER).max(0.0));
            let items: Vec<(String, bool)> = KINDS.iter().map(|(l, _)| (tr(l).to_string(), true)).collect();
            let kind = self.downloads.kind;
            let (field, picked) = field_dropdown(ui, "downloads-kind", FILTER, &items[kind].0, &items, Some(kind), true);
            field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, tr("Which downloads to show")));
            if let Some(i) = picked {
                self.downloads.kind = i;
            }
        });
    }

    fn downloads_keys(&mut self, ui: &Ui, shown: &[usize]) {
        if shown.is_empty() || self.op_dialog_open() || self.popup.is_some() || ui.ctx().egui_wants_keyboard_input() || egui::Popup::is_any_open(ui.ctx()) {
            return;
        }
        let (row, last) = (self.downloads.at_row, shown.len() - 1);
        let chosen = self.downloads.at.clone();
        let pressed = |k: Key| ui.input(|i| i.key_pressed(k) && !i.modifiers.any());
        let to = if pressed(Key::ArrowDown) {
            Some(if chosen.is_some() { (row + 1).min(last) } else { 0 })
        } else if pressed(Key::ArrowUp) {
            Some(if chosen.is_some() { row.saturating_sub(1) } else { 0 })
        } else if pressed(Key::PageDown) {
            Some((row + 10).min(last))
        } else if pressed(Key::PageUp) {
            Some(row.saturating_sub(10))
        } else if pressed(Key::Home) {
            Some(0)
        } else if pressed(Key::End) {
            Some(last)
        } else {
            None
        };
        if let Some(k) = to {
            let v = &mut self.downloads;
            (v.at, v.at_row, v.scroll) = (Some(v.all[shown[k]].0.id.clone()), k, true);
        }
        let Some(id) = chosen else { return };
        for (key, what) in [(Key::Enter, Do::Open), (Key::Space, Do::Toggle), (Key::Delete, Do::Remove)] {
            if pressed(key) {
                self.download_do(what, &id);
            }
        }
    }

    fn downloads_list(&mut self, ui: &mut Ui, shown: &[usize]) {
        const ROW: f32 = 52.0;
        let all = std::mem::take(&mut self.downloads.all);
        let mut ask: Option<(Do, String)> = None;
        egui::ScrollArea::vertical().id_salt("downloads").auto_shrink([false, false]).show(ui, |ui| {
            // the scroll bar floats over the right edge
            let (area, _) = ui.allocate_exact_size(vec2(ui.available_width() - 12.0, ROW * shown.len() as f32), Sense::hover());
            let row = |k: usize| Rect::from_min_size(pos2(area.left(), area.top() + ROW * k as f32), vec2(area.width(), ROW));
            if std::mem::take(&mut self.downloads.scroll) {
                ui.scroll_to_rect(row(self.downloads.at_row), None);
            }
            // only what's on the screen is drawn
            let view = ui.clip_rect();
            let from = ((view.top() - area.top()) / ROW).floor().max(0.0) as usize;
            let to = (((view.bottom() - area.top()) / ROW).ceil().max(0.0) as usize).min(shown.len());
            for k in from.min(to)..to {
                let (w, n) = &all[shown[k]];
                if let Some(what) = self.download_row(ui, row(k), k, w, n) {
                    ask = Some((what, w.id.clone()));
                }
            }
        });
        self.downloads.all = all;
        if let Some((what, id)) = ask {
            self.download_do(what, &id);
        }
    }

    fn download_row(&mut self, ui: &mut Ui, r: Rect, k: usize, w: &Want, n: &Now) -> Option<Do> {
        let mut ask = None;
        let s = state(w, n);
        let name = title(w, n);
        let under = detail(w, n);
        let resp = ui.interact(r, ui.scope_id().with(("download", &w.id)), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ListItem, true, format!("{name}, {under}")));
        if resp.clicked() || resp.secondary_clicked() {
            (self.downloads.at, self.downloads.at_row) = (Some(w.id.clone()), k);
        }
        let chosen = self.downloads.at.as_ref() == Some(&w.id);
        let lit = r.shrink2(vec2(0.0, 1.0));
        if chosen {
            ui.painter().rect_filled(lit, CornerRadius::same(R_PART()), ROW_SEL());
        } else if resp.contains_pointer() || resp.has_focus() {
            ui.painter().rect_filled(lit, CornerRadius::same(R_PART()), ROW_HOVER());
        }
        // until it's whole, the icon of its type: there's no file yet to ask for its own
        let whole = matches!(s, State::Done | State::Sharing);
        let path = if n.file.as_os_str().is_empty() { PathBuf::from(&name) } else { n.file.clone() };
        self.draw_icon(ui, Rect::from_center_size(pos2(r.left() + 24.0, r.center().y), vec2(24.0, 24.0)), &path, &ext_of(&name, n.folder), n.folder, if whole { 0 } else { fsx::A_OFFLINE });

        let (left, right) = (r.left() + 52.0, r.right() - 98.0);
        let t = truncated(ui, &name, FontId::proportional(13.5), TEXT(), right - left);
        ui.painter().galley(pos2(left, r.top() + 16.0 - t.size().y / 2.0), t, TEXT());
        let colour = if s == State::Failed { WARN() } else { DIM() };
        let d = truncated(ui, &under, FontId::proportional(12.0), colour, right - left);
        ui.painter().galley(pos2(left, r.top() + 34.0 - d.size().y / 2.0), d, colour);
        // how far it is, on a line of its own that's there while there's something to say
        if matches!(s, State::Running | State::Checking) || (n.got > 0 && matches!(s, State::Paused | State::Queued)) {
            let bar = Rect::from_min_max(pos2(left, r.top() + 44.0), pos2(right, r.top() + 47.0));
            match part(n) {
                None if s == State::Running => chrome::shimmer(ui, bar),
                done => {
                    ui.painter().rect_filled(bar, CornerRadius::same(2), TRACK());
                    let done = done.unwrap_or(0.0);
                    ui.painter().rect_filled(bar.with_max_x(bar.left() + bar.width() * done), CornerRadius::same(2), if s == State::Running || s == State::Checking { ACCENT() } else { FAINT() });
                }
            }
        }

        // each in its own place, whether the others are there or not
        let slot = |ui: &mut Ui, from_right: f32, glyph: &'static str, tip: &str| {
            let at = Rect::from_center_size(pos2(r.right() - 20.0 - 28.0 * from_right, r.center().y), vec2(26.0, 26.0));
            small_btn(&mut ui.new_child(egui::UiBuilder::new().id_salt(("download-button", &w.id, from_right as u8)).max_rect(at)), glyph, tip)
        };
        let toggle = match s {
            State::Queued | State::Running => Some((I_PAUSE, tr("Pause"))),
            State::Paused => Some((I_PLAY, tr("Continue"))),
            State::Failed => Some((I_REFRESH, tr("Try again"))),
            State::Sharing => Some((I_STOP, tr("Stop sharing"))),
            State::Checking | State::Done => None,
        };
        if let Some((glyph, tip)) = toggle {
            if slot(ui, 2.0, glyph, tip) {
                ask = Some(Do::Toggle);
            }
        }
        if slot(ui, 1.0, I_FOLDER, tr("Show in its folder")) {
            ask = Some(Do::ShowInFolder);
        }
        if slot(ui, 0.0, I_CLOSE, tr("Remove from the list")) {
            ask = Some(Do::Remove);
        }
        if resp.double_clicked() {
            ask = Some(Do::Open);
        }
        glass::context_menu(&resp, |ui| {
            let mut item = |ui: &mut Ui, glyph, label: &str, what| {
                if menu_item(ui, glyph, label, "") {
                    ask = Some(what);
                }
            };
            if whole {
                item(ui, I_FWD, tr("Open"), Do::Open);
            }
            if let Some((glyph, label)) = toggle {
                item(ui, glyph, label, Do::Toggle);
            }
            item(ui, I_FOLDER, tr("Show in its folder"), Do::ShowInFolder);
            item(ui, I_COPY, tr("Copy the download address"), Do::CopyAddress);
            ui.separator();
            item(ui, I_CLOSE, tr("Remove from the list"), Do::Remove);
            if s == State::Done {
                item(ui, I_DELETE, tr("Delete the file too"), Do::Erase);
            }
        });
        let place = if n.file.as_os_str().is_empty() { if w.folder.as_os_str().is_empty() { self.downloads_folder() } else { w.folder.clone() } } else { n.file.clone() };
        let mut tip = if is_torrent(w, n) { format!("{}\n{}", trf!("{size} given to others", size = fmt_size(n.up)), place.display()) } else { format!("{}\n{}", shown_address(&w.url), place.display()) };
        if s == State::Failed && !n.error.is_empty() {
            tip = format!("{}\n\n{tip}", n.error);
        }
        resp.on_hover_text(tip);
        ask
    }

    // ------------------------------------------------------------------ its dialogs

    /// The dialog that adds downloads, with `urls` in it, or with the address on the clipboard if there's one.
    pub(super) fn add_download(&mut self, urls: Option<Vec<String>>) {
        let clipboard = urls.is_none().then(|| {
            // comes as a paste a moment later: that way it's the same on every system
            self.ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
            Instant::now()
        });
        self.downloads.adding = Some(Adding { urls: urls.unwrap_or_default().join("\n"), folder: None, name: String::new(), sum: String::new(), focus: true, clipboard });
    }

    pub(super) fn downloads_dialogs(&mut self, ctx: &egui::Context) {
        self.remove_check(ctx);
        self.add_dialog(ctx);
        self.show_handed_torrent();
        self.choose_dialog(ctx);
        self.keep_links();
        self.keep_browsers();
    }

    /// Tells the browsers once, and again whenever the switch or a policy changes, whether their extension finds Daleris.
    fn keep_browsers(&mut self) {
        let on = self.settings.browser_downloads;
        if self.picker.is_some() || !self.writes_settings() || self.downloads.browsers == Some(on) {
            return;
        }
        // somebody is only told when it was their click
        let first = self.downloads.browsers.replace(on).is_none();
        self.aside("keep-browsers", move || if first { crate::browser::keep(on) } else { crate::browser::connect(on) }, move |app, done| {
            let Err(e) = done else { return };
            log::warn!("couldn't tell the browsers: {}", crate::logging::private(&e));
            if !first {
                if on && !policy::is_fixed("browser_downloads") {
                    app.settings.browser_downloads = false;
                    app.save_settings();
                }
                app.toast(e, true);
            }
        });
    }

    /// Tells the system once, and again whenever the switch or a policy changes, who opens magnet links.
    fn keep_links(&mut self) {
        let on = self.settings.torrents_links && torrents_on();
        if !crate::links::WORKS || self.picker.is_some() || !self.writes_settings() || self.downloads.linked == Some(on) {
            return;
        }
        self.downloads.linked = Some(on);
        self.aside("links", move || crate::links::set(on), move |app, done| {
            if let Err(e) = done {
                log::warn!("magnet links: {}", crate::logging::private(&e));
                if on && !policy::is_fixed("torrents_links") {
                    app.settings.torrents_links = false;
                    app.save_settings();
                }
                app.toast(e, true);
            }
        });
    }

    /// Magnet links and .torrent files that came with the start of this window, or of another.
    fn open_torrents(&mut self, what: Vec<String>) {
        if what.is_empty() || self.picker.is_some() || !torrents_on() {
            return;
        }
        self.acts.push(Act::Downloads);
        let (links, files): (Vec<String>, Vec<String>) = what.into_iter().partition(|w| download::is_address(w));
        if files.is_empty() && links.len() == 1 {
            return self.choose(links.into_iter().next().unwrap_or_default(), None, String::new());
        }
        if !links.is_empty() {
            self.add_download(Some(links));
        }
        if !files.is_empty() {
            self.add_torrent_files(files.iter().map(|f| local_path(f)).collect(), None, String::new());
        }
    }

    /// What came with the start of this window, or of another.
    pub(super) fn take_offers(&mut self, what: Vec<Offer>) {
        let mut torrents = Vec::new();
        for o in what {
            match o {
                Offer::Torrent(t) => torrents.push(t),
                o => self.git_offered(o),
            }
        }
        self.open_torrents(torrents);
    }

    fn handed(&mut self, what: Vec<Offer>) {
        // that one is said while the person is in the browser, and goes on there
        let quiet = what.iter().all(|o| matches!(o, Offer::Server(..)));
        self.take_offers(what);
        if quiet {
            return;
        }
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        #[cfg(windows)]
        daleris_integration::front::bring_to_front(self.hwnd);
    }

    /// One is shown to choose from, of several all that's in them is taken.
    fn add_torrent_files(&mut self, files: Vec<PathBuf>, folder: Option<PathBuf>, name: String) {
        let one = files.len() == 1;
        let read = move || files.iter().map(|f| read_torrent(f)).collect::<Vec<_>>();
        self.aside("read-torrents", read, move |app, read| {
            let bad = read.iter().any(Option::is_none);
            let all: Vec<_> = read.into_iter().flatten().map(whole_torrent).collect();
            if bad {
                app.toast(tr("This torrent can't be read"), true);
            }
            if one {
                if let Some((w, d)) = all.into_iter().next() {
                    let on = vec![true; d.files.len()];
                    app.downloads.choosing = Some(Choosing { want: Want { folder: folder.unwrap_or_default(), name, ..w }, what: Some(d), on, reading: false, error: String::new() });
                }
            } else {
                app.want(all.into_iter().map(|a| a.0).collect());
            }
        });
    }

    /// Shows what's in the torrent at an address before it starts.
    fn choose(&mut self, url: String, folder: Option<PathBuf>, name: String) {
        let want = Want { id: download::new_id(), url, folder: folder.unwrap_or_default(), name, go: Go::Look, ..Default::default() };
        self.want(vec![want.clone()]);
        self.downloads.choosing = Some(Choosing { want, what: None, on: Vec::new(), reading: false, error: String::new() });
    }

    /// A torrent the browser handed over waits for somebody to choose from it: in the window that's in front.
    fn show_handed_torrent(&mut self) {
        if !self.was_focused || self.op_dialog_open() || self.picker.is_some() {
            return;
        }
        let waits = |(w, n): &&(Want, Now)| w.go == Go::Look && crate::fetch::from_browser(w) && n.torrent && n.size > 0;
        if let Some((want, _)) = self.downloads.all.iter().find(waits).cloned() {
            self.downloads.choosing = Some(Choosing { want, what: None, on: Vec::new(), reading: false, error: String::new() });
        }
    }

    fn choose_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut c) = self.downloads.choosing.take() else { return };
        // what the process that looked into it found
        if c.what.is_none() && !c.reading && c.error.is_empty() {
            if let Some((_, n)) = self.downloads.get(&c.want.id) {
                if n.state == State::Failed {
                    c.error = if n.error.is_empty() { tr("This torrent can't be read").into() } else { n.error.clone() };
                } else if n.torrent && n.size > 0 {
                    c.reading = true;
                    let (id, file) = (c.want.id.clone(), download::list_dir().unwrap_or_default().join(format!("{}.torrent", c.want.id)));
                    self.aside("read-torrents", move || read_torrent(&file), move |app, read| {
                        if let Some(c) = app.downloads.choosing.as_mut().filter(|c| c.want.id == id) {
                            match read {
                                Some((_, d)) => (c.on, c.what) = (vec![true; d.files.len()], Some(d)),
                                None => c.error = tr("This torrent can't be read").into(),
                            }
                        }
                    });
                }
            }
        }
        const LIST: f32 = 208.0;
        const ROW: f32 = 26.0;
        let usual = self.downloads_folder();
        let (mut go, mut cancel, mut pick) = (false, false, false);
        let modal = egui::Modal::new(egui::Id::unique("choose_files")).frame(dialog_frame(ctx)).show(ctx, |ui| {
            let width = (ctx.content_rect().width() - 100.0).clamp(360.0, 560.0);
            ui.set_width(width);
            ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0_f32, LINE());
            let name = match &c.what {
                Some(d) if c.want.name.is_empty() => d.name.clone(),
                _ => title(&c.want, &Now::default()),
            };
            let shown = truncated(ui, &name, FontId::proportional(16.0), TEXT(), width);
            let (r, resp) = ui.allocate_exact_size(vec2(width, 22.0), Sense::hover());
            resp.on_hover_text(&name);
            ui.painter().galley(r.left_top(), shown, TEXT());
            ui.add_space(12.0);
            let folder = if c.want.folder.as_os_str().is_empty() { &usual } else { &c.want.folder };
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let label = tr("Folder");
                let (r, _) = ui.allocate_exact_size(vec2(text_w(ui, label, 13.5) + 8.0, by_look(30.0, 32.0)), Sense::hover());
                ui.painter().text(r.left_center(), Align2::LEFT_CENTER, label, FontId::proportional(13.5), TEXT());
                let name = truncated(ui, &file_name(folder), FontId::proportional(13.5), TEXT(), ui.available_width() - 60.0);
                let name = name.rows.first().map(|r| r.text()).unwrap_or_default();
                pick = button(ui, Some(I_FOLDER), &name, true).on_hover_text(folder.display().to_string()).clicked();
            });
            ui.add_space(8.0);
            let rows: Vec<usize> = c.what.iter().flat_map(|d| d.files.iter().enumerate().filter(|(_, f)| f.real).map(|(i, _)| i)).collect();
            let size: u64 = c.what.iter().flat_map(|d| rows.iter().filter(|i| c.on[**i]).map(|i| d.files[*i].size)).sum();
            let some = rows.iter().any(|i| c.on[*i]);
            let all = rows.iter().all(|i| c.on[*i]);
            // a line of the list: its box, its name and its size
            let line = |ui: &mut Ui, on: &mut bool, partly: bool, text: &str, size: &str, enabled: bool| -> bool {
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width() - 12.0, ROW), if enabled { Sense::click() } else { Sense::hover() });
                if enabled && resp.hovered() {
                    ui.painter().rect_filled(r, CornerRadius::same(R_BUTTON()), ROW_HOVER());
                }
                let sized = ui.painter().layout_no_wrap(size.to_string(), FontId::proportional(12.0), DIM());
                let sx = r.right() - 8.0 - sized.size().x;
                ui.painter().galley(pos2(sx, r.center().y - sized.size().y / 2.0), sized, DIM());
                let room = Rect::from_min_max(pos2(r.left() + 6.0, r.top()), pos2(r.left() + 28.0, r.bottom()));
                let mut inner = ui.new_child(egui::UiBuilder::new().id_salt(("choose", text)).max_rect(room).layout(egui::Layout::left_to_right(egui::Align::Center)));
                // an empty one is seen too
                let looks = &mut inner.visuals_mut().widgets;
                [&mut looks.inactive, &mut looks.hovered, &mut looks.active].into_iter().for_each(|w| w.bg_stroke = Stroke::new(1.0_f32, FAINT()));
                let boxed = inner.add_enabled(enabled, egui::Checkbox::without_text(on).indeterminate(partly));
                boxed.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, enabled, *on, text));
                let colour = if enabled { TEXT() } else { DIM() };
                let t = truncated(ui, text, FontId::proportional(13.5), colour, sx - 12.0 - room.right());
                let whole = !t.elided;
                ui.painter().galley(pos2(room.right() + 2.0, r.center().y - t.size().y / 2.0), t, colour);
                let flip = resp.clicked();
                if flip {
                    *on = !*on;
                }
                if !whole {
                    resp.on_hover_text(text);
                }
                flip || boxed.changed()
            };
            let mut every = all;
            if line(ui, &mut every, some && !all, tr("All files"), &if rows.is_empty() { String::new() } else { fmt_size(size) }, !rows.is_empty()) {
                rows.iter().for_each(|i| c.on[*i] = every);
            }
            ui.painter().hline(ui.min_rect().x_range(), ui.cursor().top(), Stroke::new(1.0_f32, LINE()));
            let area = Rect::from_min_size(ui.cursor().min, vec2(width, LIST));
            let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(area));
            ui.allocate_rect(area, Sense::hover());
            match &c.what {
                Some(d) => {
                    inner.spacing_mut().item_spacing.y = 0.0;
                    egui::ScrollArea::vertical().id_salt("choose-files").auto_shrink([false, false]).show_rows(&mut inner, ROW, rows.len(), |ui, range| {
                        for i in &rows[range] {
                            let f = &d.files[*i];
                            line(ui, &mut c.on[*i], false, &f.path.to_string_lossy(), &fmt_size(f.size), true);
                        }
                    });
                }
                None => {
                    let (text, colour) = if c.error.is_empty() { (tr("Looking for what's in it"), DIM()) } else { (c.error.as_str(), WARN()) };
                    let t = truncated(ui, text, FontId::proportional(13.5), colour, width - 20.0);
                    inner.painter().galley(area.center() - t.size() / 2.0, t, colour);
                    if c.error.is_empty() {
                        chrome::shimmer(&inner, Rect::from_center_size(area.center() + vec2(0.0, 24.0), vec2(160.0, 3.0)));
                    }
                }
            }
            ui.add_space(14.0);
            let ready = c.error.is_empty() && (c.what.is_none() || some);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                cancel = ui.add(secondary_button(tr("Cancel"))).clicked();
                go = ui.add_enabled(ready, primary_button(tr("Download"), ready)).clicked() || (ready && ops::enter_says_yes(ui));
            });
        });
        if go {
            let mut w = c.want;
            (w.go, w.pick) = (Go::Run, torrent::pick_text(&c.on));
            let v = &mut self.downloads;
            (v.kind, v.at, v.scroll) = (0, Some(w.id.clone()), true);
            return self.want(vec![w]);
        }
        if cancel || modal.should_close() {
            // one from a file was never asked for
            if c.want.go == Go::Look {
                c.want.go = Go::Remove;
                self.want(vec![c.want]);
            }
            return;
        }
        self.downloads.choosing = Some(c);
        if pick {
            self.pick_folder(|app, p| {
                if let Some(c) = &mut app.downloads.choosing {
                    c.want.folder = p;
                }
            });
        }
    }

    fn add_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut a) = self.downloads.adding.take() else { return };
        if a.clipboard.is_some_and(|t| t.elapsed() > Duration::from_millis(700)) {
            a.clipboard = None;
        } else if a.clipboard.is_some() {
            // anything else on the clipboard stays out of the field
            let got = ctx.input_mut(|i| {
                let at = i.events.iter().position(|e| matches!(e, egui::Event::Paste(_)))?;
                if let egui::Event::Paste(t) = i.events.remove(at) { Some(t) } else { None }
            });
            if let Some(t) = got {
                a.clipboard = None;
                if a.urls.is_empty() {
                    a.urls = addresses(&t).join("\n");
                }
            }
        }
        let usual = self.downloads_folder();
        let (mut go, mut cancel, mut pick, mut file) = (false, false, false, false);
        let modal = egui::Modal::new(egui::Id::unique("add_download")).frame(dialog_frame(ctx)).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 100.0).clamp(360.0, 560.0));
            ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0_f32, LINE());
            ui.label(egui::RichText::new(tr("Add link")).size(16.0).strong());
            ui.add_space(12.0);
            let label_w = [tr("Address"), tr("Folder"), tr("Name"), tr("Checksum")].iter().map(|l| text_w(ui, l, 13.5)).fold(0.0, f32::max) + 16.0;
            let line = |ui: &mut Ui, label: &str, tip: &str, control: &mut dyn FnMut(&mut Ui)| {
                // the name of a tall field is beside its first line
                let all = egui::Layout::left_to_right(egui::Align::TOP);
                ui.allocate_ui_with_layout(vec2(ui.available_width(), 30.0), all, |ui| {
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
            let urls = addresses(&a.urls);
            let one = a.urls.split_whitespace().nth(1).is_none();
            let mut in_urls = false;
            line(ui, tr("Address"), tr("One address a line"), &mut |ui| {
                egui::ScrollArea::vertical().id_salt("add-urls").min_scrolled_height(96.0).max_height(96.0).show(ui, |ui| {
                    let bad = !a.urls.trim().is_empty() && urls.is_empty();
                    let mut edit = egui::TextEdit::multiline(&mut a.urls).desired_rows(4).desired_width(ui.available_width()).margin(egui::Margin::symmetric(4, 6));
                    if bad {
                        edit = edit.text_color(WARN());
                    }
                    let r = ui.add(edit);
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, tr("Address")));
                    if std::mem::take(&mut a.focus) {
                        r.request_focus();
                    }
                    in_urls = r.has_focus();
                    if bad {
                        r.on_hover_text(if torrents_on() { tr("Only addresses that start with http:// or https://, and magnet links") } else { tr("Only addresses that start with http:// or https://") });
                    }
                });
            });
            let folder = a.folder.as_ref().unwrap_or(&usual);
            line(ui, tr("Folder"), "", &mut |ui| {
                let name = truncated(ui, &file_name(folder), FontId::proportional(13.5), TEXT(), ui.available_width() - 60.0);
                let name = name.rows.first().map(|r| r.text()).unwrap_or_default();
                let b = ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| button(ui, Some(I_FOLDER), &name, true)).inner;
                pick = b.on_hover_text(folder.display().to_string()).clicked();
            });
            // one name or checksum can't be that of several files
            let several = tr("Only for a single address");
            let bad_name = one && a.name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']);
            let sum = a.sum.trim().to_ascii_lowercase();
            // each piece of a torrent has its own
            let files = one && urls.first().is_some_and(|u| has_files(u));
            let bad_sum = one && !files && !sum.is_empty() && !is_sum(&sum);
            let field = |ui: &mut Ui, one: bool, text: &mut String, hint: &str, name: &str, bad: Option<&str>| {
                let mut edit = egui::TextEdit::singleline(text).hint_text(hint).desired_width(ui.available_width()).min_size(vec2(0.0, 30.0)).align(Align2::LEFT_CENTER);
                if bad.is_some() {
                    edit = edit.text_color(WARN());
                }
                let r = ui.add_enabled(one, edit);
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, one, name));
                let r = r.on_disabled_hover_text(if files { tr("Not for a torrent, where every piece has one") } else { several });
                if let Some(why) = bad {
                    r.on_hover_text(why);
                }
            };
            line(ui, tr("Name"), tr("What the server calls it, unless something else is here"), &mut |ui| field(ui, one, &mut a.name, tr("optional"), tr("Name"), bad_name.then_some(tr("A file name can't contain any of these characters: \\ / : * ? \" < > |"))));
            line(ui, tr("Checksum"), tr("What the site says the file's SHA-256 or SHA-512 is. It's checked once everything is there."), &mut |ui| field(ui, one && !files, &mut a.sum, tr("optional"), tr("Checksum"), bad_sum.then_some(tr("A SHA-256 has 64 digits from 0 to 9 and a to f, a SHA-512 has 128"))));
            ui.add_space(10.0);
            let ready = !urls.is_empty() && !bad_name && !bad_sum;
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                cancel = ui.add(secondary_button(tr("Cancel"))).clicked();
                // among the addresses, Enter starts another line, unless Ctrl is held
                let enter = ops::enter_says_yes(ui) && (!in_urls || ui.input(|i| i.modifiers.command));
                go = ui.add_enabled(ready, primary_button(tr("Add"), ready)).clicked() || (ready && enter);
                if torrents_on() {
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| file = button(ui, None, tr("Open .torrent file…"), true).clicked());
                }
            });
        });
        if file {
            let (folder, name) = (a.folder.clone(), a.name.trim().to_string());
            self.aside("pick-torrent", || shell::pick_file_of("torrent"), |app, p| {
                if let Some(p) = p {
                    app.downloads.adding = None;
                    app.add_torrent_files(vec![p], folder, name);
                }
            });
        }
        if go {
            let one = addresses(&a.urls);
            let single = one.len() == 1;
            if single && has_files(&one[0]) {
                return self.choose(one[0].clone(), a.folder, a.name.trim().to_string());
            }
            let wants: Vec<Want> = one
                .into_iter()
                .map(|url| Want {
                    id: download::new_id(),
                    url,
                    folder: a.folder.clone().unwrap_or_default(),
                    name: if single { a.name.trim().to_string() } else { String::new() },
                    sum: if single { a.sum.trim().to_ascii_lowercase() } else { String::new() },
                    ..Default::default()
                })
                .collect();
            let v = &mut self.downloads;
            // seen, whatever was shown before
            (v.kind, v.at, v.scroll) = (0, wants.last().map(|w| w.id.clone()), true);
            self.want(wants);
            return;
        }
        if cancel || modal.should_close() {
            return;
        }
        self.downloads.adding = Some(a);
        if pick {
            self.pick_folder(|app, p| {
                if let Some(a) = &mut app.downloads.adding {
                    a.folder = Some(p);
                }
            });
        }
    }

    /// What was fetched of an unfinished download goes with it, so it's asked first.
    fn remove_check(&mut self, ctx: &egui::Context) {
        let Some(id) = self.downloads.sure.take() else { return };
        let Some((mut w, n)) = self.downloads.get(&id).cloned() else { return };
        let (mut go, mut cancel) = (false, false);
        let modal = egui::Modal::new(egui::Id::unique("remove_download")).frame(dialog_frame(ctx)).show(ctx, |ui| {
            ui.set_width(420.0_f32.min(ctx.content_rect().width() - 80.0));
            ui.label(egui::RichText::new(tr("Remove this download?")).size(16.0).strong());
            ui.add_space(6.0);
            ui.label(trf!("\"{name}\" isn't finished. The {size} that are already here are deleted.", name = title(&w, &n), size = fmt_size(n.got)));
            ui.add_space(12.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                cancel = chrome::plain_button(ui, tr("Cancel")).clicked();
                let remove = egui::Button::new(egui::RichText::new(tr("Remove")).color(by_look(Color32::WHITE, on_accent(pal().dark)))).corner_radius(by_look(R_BUTTON(), R_FIELD())).min_size(by_look(egui::Vec2::ZERO, vec2(96.0, 32.0)));
                go = ui.add(chrome::Filled(remove, DANGER())).clicked() || ops::enter_says_yes(ui);
            });
        });
        if go {
            w.go = Go::Remove;
            self.want(vec![w]);
        } else if !cancel && !modal.should_close() {
            self.downloads.sure = Some(id);
        }
    }

    // ------------------------------------------------------------------ the bottom bar

    /// Every download that's going on, as one.
    pub(super) fn download_status(&mut self, ui: &mut Ui) {
        let going: Vec<&(Want, Now)> = self.downloads.all.iter().filter(|(w, n)| listed(w) && matches!(state(w, n), State::Running | State::Checking)).collect();
        if going.is_empty() || !self.settings.transfer_bar {
            return;
        }
        let known = going.iter().filter(|d| d.1.size > 0).fold((0u64, 0u64), |s, d| (s.0 + d.1.got.min(d.1.size), s.1 + d.1.size));
        let frac = (known.1 > 0).then(|| (known.0 as f64 / known.1 as f64) as f32);
        let speed: u64 = going.iter().map(|d| d.1.speed).sum();
        let mut lines: Vec<String> = going.iter().take(12).map(|(w, n)| format!("{}: {}", title(w, n), detail(w, n))).collect();
        if going.len() > lines.len() {
            let more = going.len() - lines.len();
            lines.push(trn!(more, "and {n} more", "and {n} more"));
        }
        let speed = if speed > 0 { format!("{}/s", fmt_size(speed)) } else { String::new() };
        if App::bar_progress(ui, I_DOWNLOAD, frac, Some(&speed), tr("Show the downloads"), &lines.join("\n")).clicked() {
            self.acts.push(Act::Downloads);
        }
    }

    // ------------------------------------------------------------------ Settings > Downloads

    pub(super) fn page_downloads(&mut self, ui: &mut Ui) {
        let mut ch = false;
        settings_page::group(ui, |ui| {
            let fixed = policy::is_fixed("downloads_folder");
            let own = !self.settings.downloads_folder.is_empty();
            let folder = self.downloads_folder().display().to_string();
            let (mut pick, mut usual) = (false, false);
            settings_page::row(ui, 0.0, tr("Folder for downloads"), Some(egui::RichText::new(&folder).monospace().size(12.0).color(DIM())), &folder, |ui| {
                let b = button(ui, Some(I_FOLDER), tr("Choose folder…"), !fixed);
                pick = b.clicked();
                usual = icon_button(ui, I_UNDO, tr("Back to the system's Downloads folder"), own && !fixed).clicked();
                if fixed {
                    settings_page::managed_note(ui);
                }
                b
            });
            if pick {
                self.pick_folder(|app, p| {
                    app.settings.downloads_folder = p.to_string_lossy().into_owned();
                    app.save_settings();
                });
            } else if usual {
                self.settings.downloads_folder.clear();
                ch = true;
            }
            ch |= settings_page::switch_row(ui, 0.0, &mut self.settings.downloads_by_type, "downloads_by_type", tr("Sort into folders by type"), tr("Pictures, videos, music, documents, archives and programs each go into a folder of their own in there."), None);
        });
        ui.add_space(22.0);
        settings_page::group(ui, |ui| {
            let s = &mut self.settings;
            for (key, label, tip, value, most) in [
                ("downloads_at_once", tr("Downloads at the same time"), tr("The others wait for their turn."), &mut s.downloads_at_once, MOST_AT_ONCE),
                ("downloads_connections", tr("Connections per file"), tr("Large files come in this many pieces at once, where the server allows it. That's often faster."), &mut s.downloads_connections, MOST_CONNECTIONS),
            ] {
                let items: Vec<(String, bool)> = (1..=most).map(|n| (n.to_string(), true)).collect();
                if let Some(i) = settings_page::dropdown_row(ui, 0.0, key, label, tip, &value.to_string(), &items, Some(*value as usize - 1)) {
                    *value = i as u32 + 1;
                    ch = true;
                }
            }
            ch |= limit_row(ui, "downloads_limit", tr("Speed limit"), tr("For all downloads together, so there's something left for everything else. Empty for no limit."), &mut self.settings.downloads_limit);
        });
        self.browsers_card(ui);
        if torrents_on() {
            ui.add_space(22.0);
            settings_page::section(ui, tr("Torrents"), "", |ui| {
                let s = &mut self.settings;
                let items: Vec<(String, bool)> = [tr("Off"), tr("Until as much was given as taken"), tr("Always")].iter().map(|l| (l.to_string(), true)).collect();
                let at = policy::SHARES.iter().position(|w| *w == s.torrents_share).unwrap_or(0);
                if let Some(i) = settings_page::dropdown_row(ui, 0.0, "torrents_share", tr("Share after finishing"), tr("Torrents come from people who have them already. While one is fetched, what's there is given to others too, and with this also afterwards."), &items[at].0, &items, Some(at)) {
                    s.torrents_share = policy::SHARES[i].into();
                    ch = true;
                }
                ch |= limit_row(ui, "torrents_limit", tr("Upload limit"), tr("How fast others get something, for all torrents together. Empty for no limit."), &mut s.torrents_limit);
                ch |= settings_page::switch_row(ui, 0.0, &mut s.torrents_upnp, "torrents_upnp", tr("Open a port in the router (UPnP)"), tr("Lets others reach this PC by themselves, which can be faster. Only while a torrent is on, and only where the router allows it."), None);
                if crate::links::WORKS {
                    let tip = if cfg!(windows) { tr("For your account only. Where another program has them already, Windows asks which one to use, or it's chosen under Default apps in Windows's settings.") } else { tr("For your account only. Turning it off gives them back to the program that had them.") };
                    ch |= settings_page::switch_row(ui, 0.0, &mut s.torrents_links, "torrents_links", tr("Open magnet links and .torrent files with Daleris"), tip, None);
                }
            });
        }
        if ch {
            self.save_settings();
        }
    }
}

/// Where the browsers' extension is: the Chrome Web Store, or how to add it by hand.
pub(super) fn open_extension(store: bool) {
    shell::open_url(if store { "https://chromewebstore.google.com/detail/dngbiojehmgjloocdnkgkanajmhcjhgp" } else { "https://github.com/MyDrift-user/daleris/blob/main/extension/README.md#firefox" });
}

/// A speed limit: a number of MB/s, or nothing for none.
fn limit_row(ui: &mut Ui, key: &'static str, label: &str, tip: &str, value: &mut u32) -> bool {
    let fixed = policy::is_fixed(key);
    let now = *value;
    let mut set = None;
    settings_page::row(ui, 0.0, label, None, tip, |ui| {
        ui.label("MB/s");
        // what's being typed, and the limit from before, which Esc brings back. Each number counts at once: the field
        // can be gone before it's done, with another page
        let id = egui::Id::unique(("limit", key));
        let typing = ui.memory(|m| m.has_focus(id)).then(|| ui.data(|d| d.get_temp::<(String, u32)>(id))).flatten();
        let (mut text, before) = typing.unwrap_or_else(|| (limit_text(now), now));
        let bad = limit_from(&text).is_none();
        let mut edit = egui::TextEdit::singleline(&mut text).id(id).hint_text(tr("No limit")).desired_width(82.0).min_size(vec2(0.0, 30.0)).align(Align2::LEFT_CENTER);
        if bad {
            edit = edit.text_color(WARN());
        }
        let r = ui.add_enabled(!fixed, edit);
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, !fixed, label));
        if r.changed() {
            set = limit_from(&text).filter(|l| *l != now);
        }
        if r.has_focus() {
            ui.data_mut(|d| d.insert_temp(id, (text, before)));
        } else {
            ui.data_mut(|d| d.remove::<(String, u32)>(id));
            if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
                set = Some(before).filter(|l| *l != now);
            }
        }
        if fixed {
            settings_page::managed_note(ui);
        }
        r
    });
    if let Some(l) = set {
        *value = l;
    }
    set.is_some()
}

impl App {
    /// The browsers this person has that the extension is for, and whether the one shop that has it is for any of them.
    pub(super) fn browsers_here(&mut self) -> (Vec<&'static str>, bool) {
        // the disk is asked beside the window, now and then, as one can be installed meanwhile
        if self.browsers.1.is_none_or(|t| t.elapsed() > Duration::from_secs(5)) {
            self.browsers.1 = Some(Instant::now());
            self.aside("browsers", crate::browser::browsers, |app, all| app.browsers.0 = all);
        }
        let here: Vec<&str> = self.browsers.0.iter().filter(|b| b.1).map(|b| b.0).collect();
        let store = here != ["Firefox"]; // i18n-ignore: a browser's name
        (here, store)
    }

    /// Where the browsers' extension is connected.
    fn browsers_card(&mut self, ui: &mut Ui) {
        let (here, store) = self.browsers_here();
        let names = here.join(", ");
        ui.add_space(14.0);
        let (mut ch, mut get) = (false, false);
        settings_page::group(ui, |ui| {
            let tip = if here.is_empty() {
                tr("None of the browsers this works with is here: Chrome, Edge, Brave, Chromium, Vivaldi and Firefox").to_string()
            } else {
                trf!("Lets the extension in {browsers} hand downloads over to Daleris, with your sign-in to the site. The browser goes on itself whenever Daleris doesn't take one.", browsers = names)
            };
            ui.add_enabled_ui(!here.is_empty(), |ui| ch = settings_page::switch_row(ui, 0.0, &mut self.settings.browser_downloads, "browser_downloads", tr("Take over downloads from the browser"), &tip, None));
            let items: Vec<(String, bool)> = [tr("From the start"), tr("When it's done"), tr("Never")].iter().map(|l| (l.to_string(), true)).collect();
            let at = policy::DOWNLOAD_WINDOWS.iter().position(|w| *w == self.settings.download_window).unwrap_or(0);
            ui.add_enabled_ui(!here.is_empty() && self.settings.browser_downloads, |ui| {
                if let Some(i) = settings_page::dropdown_row(ui, 0.0, "download_window", tr("Small window for them"), tr("Says how far a download from the browser is and where it goes, and opens it or its folder when it's done. Also while no other window of Daleris is open."), &items[at].0, &items, Some(at)) {
                    self.settings.download_window = policy::DOWNLOAD_WINDOWS[i].into();
                    ch = true;
                }
            });
            let tip = if store { tr("Opens it in the Chrome Web Store, which is for Edge, Brave, Chromium and Vivaldi too.") } else { tr("Opens the page that says how to add it to your browser.") };
            settings_page::row(ui, 0.0, tr("Extension for the browser"), None, tip, |ui| {
                let b = settings_page::button(ui, Some(I_DOWNLOAD), tr("Get it"), true);
                get = b.clicked();
                b
            });
        });
        if get {
            open_extension(store);
        }
        if ch {
            self.save_settings();
        }
    }
}

/// The most downloads at the same time, and connections for one of them.
pub(super) const MOST_AT_ONCE: u32 = 10;
pub(super) const MOST_CONNECTIONS: u32 = 16;

#[cfg(test)]
mod tests {
    use super::*;

    fn d(go: Go, state: State, tries: (u32, u32)) -> (Want, Now) {
        (Want { id: "1".into(), url: "https://me:secret@www.example.org/a/My%20file.zip?key=1".into(), go, tries: tries.0, ..Default::default() }, Now { state, tries: tries.1, ..Default::default() })
    }

    #[test]
    fn what_was_just_asked_for_counts() {
        for (go, is, tries, want) in [
            (Go::Pause, State::Running, (0, 0), State::Paused),
            (Go::Pause, State::Done, (0, 0), State::Done),
            (Go::Run, State::Paused, (0, 0), State::Queued),
            (Go::Run, State::Failed, (0, 0), State::Failed),
            (Go::Run, State::Failed, (1, 0), State::Queued),
        ] {
            let (w, n) = d(go, is, tries);
            assert_eq!(state(&w, &n), want, "{go:?} {is:?} {tries:?}");
        }
        let mut v = DownloadsView::default();
        let (w, n) = d(Go::Pause, State::Running, (0, 0));
        v.asked.push((w.clone(), Instant::now()));
        // the disk doesn't have it yet
        v.take(vec![(Want { go: Go::Run, ..w }, n)]);
        assert_eq!(v.all.len(), 1);
        assert_eq!(state(&v.all[0].0, &v.all[0].1), State::Paused);
    }

    #[test]
    fn names_and_addresses_without_secrets() {
        let (mut w, n) = d(Go::Run, State::Queued, (0, 0));
        assert_eq!(title(&w, &n), "My file.zip");
        assert_eq!(shown_address(&w.url), "https://www.example.org/a/My%20file.zip");
        w.url = "https://example.org".into();
        assert_eq!((title(&w, &n), shown_address(&w.url)), ("example.org".to_string(), "https://example.org".to_string()));
    }

    #[test]
    fn only_a_text_of_addresses_is_one() {
        assert_eq!(addresses("https://a.example/1\r\n https://a.example/2\nhttps://a.example/1\n"), ["https://a.example/1", "https://a.example/2"]);
        assert!(addresses("see https://a.example/1").is_empty() && addresses("").is_empty());
        assert!(is_sum(&"0f".repeat(32)) && is_sum(&"A1".repeat(64)) && !is_sum(&"0g".repeat(32)) && !is_sum("abc"));
    }

    #[test]
    fn a_limit_is_a_number_of_megabytes() {
        assert_eq!([limit_from(""), limit_from("2"), limit_from(" 1,5 "), limit_from("0"), limit_from("0.0001")], [Some(0), Some(2048), Some(1536), Some(0), Some(1)]);
        assert!(limit_from("fast").is_none() && limit_from("-1").is_none() && limit_from("inf").is_none());
        assert_eq!((limit_text(0), limit_text(2048), limit_from(&limit_text(1536))), (String::new(), "2".to_string(), Some(1536)));
    }
}
