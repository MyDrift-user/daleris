//! The file list (virtualised details view and icon grid), item and background
//! context menus, drag & drop, and the preview pane.

use super::*;

/// One column of the details view.
#[derive(Clone)]
pub(super) struct ColSpec {
    id: &'static str,
    label: &'static str,
    sort: Option<SortKey>,
    w: f32,
}

/// Space left of the first column, and right of the last.
const COL_LEFT: f32 = 12.0;
/// How large the text of the columns beside the name is.
fn cell() -> f32 {
    by_look(12.5, 13.5)
}

fn col_right() -> f32 {
    by_look(16.0, 8.0)
}

/// How far the text in a row stays from the end of what's in sight of the row.
const TEXT_END: f32 = 8.0;

/// What of the list's width its rows fill, in Daleris's own look, where their box is never wider than what's in sight.
fn in_sight(list: egui::Rangef) -> egui::Rangef {
    if own() { egui::Rangef::new(list.min + 8.0, list.max - 8.0) } else { list }
}

/// Text in a column, cut short with dots where there's no more `room`. None where that leaves nothing to read, as in a
/// column of which only the beginning is in sight.
fn cell_text(ui: &Ui, text: &str, font: FontId, colour: Color32, room: f32) -> Option<Arc<egui::Galley>> {
    const LEAST: f32 = 34.0;
    if room <= 0.0 {
        return None;
    }
    let g = truncated(ui, text, font, colour, room);
    (room >= LEAST || !g.elided).then_some(g)
}

impl App {
    /// The columns and their widths: what you set by dragging, otherwise sensible defaults.
    /// Name fills the space that's left; Type shows every type name in full when there is
    /// room for that, and otherwise is as wide as the average type name.
    fn columns(&self, ui: &Ui, t: &Tab, full: f32) -> Vec<ColSpec> {
        // widths are kept as they are without zoom
        let z = self.settings.zoom();
        let mut cols = self.columns_unzoomed(ui, t, (full - COL_LEFT - col_right()) / z + COL_LEFT + col_right());
        cols.iter_mut().for_each(|c| c.w *= z);
        cols
    }

    fn columns_unzoomed(&self, ui: &Ui, t: &Tab, full: f32) -> Vec<ColSpec> {
        let search = t.searching();
        let user = |id: &str| self.settings.col_w.get(id).copied();
        let status_w = if t.in_cloud || (search && !self.clouds.is_empty()) { 60.0 } else { 0.0 };
        let modified = user("modified").unwrap_or(140.0);
        let size = user("size").unwrap_or(90.0);
        // about the last commit of each item, in a repository
        let mut commits: Vec<ColSpec> = Vec::new();
        if !search && self.in_git(t) {
            for (on, id, label, w) in [(self.settings.git_col_message, "gitmsg", tx("Last commit"), 260.0), (self.settings.git_col_author, "gitwho", tx("Commit by"), 130.0), (self.settings.git_col_date, "gitdate", tx("Commit date"), 140.0)] {
                if on {
                    commits.push(ColSpec { id, label, sort: None, w: user(id).unwrap_or(w) });
                }
            }
        }
        let mut fixed = modified + size + status_w + commits.iter().map(|c| c.w).sum::<f32>();
        let ty = if search {
            0.0
        } else {
            let w = user("type").unwrap_or_else(|| {
                let (max_w, avg_w) = self.type_widths(ui, t);
                let room = full - COL_LEFT - col_right() - fixed - 260.0; // keep ~260 px for names
                let avg = avg_w.max(70.0);
                // narrower where a list would have to be scrolled sideways for a few points
                let fits = room + 60.0;
                if room >= max_w { max_w } else if (avg - 20.0..avg).contains(&fits) { fits } else { avg }
            });
            fixed += w;
            w
        };
        let room = full - COL_LEFT - col_right() - fixed;
        // Where in the files it was found. The folder is there too, unless it's the same for all or there's no room:
        // then pointing at the text says it.
        let reads = t.search.as_ref().filter(|s| s.reads());
        let folders = search && reads.is_none_or(|s| !s.index.skip.shallow && room >= 560.0);
        let folder = if folders { user("folder").unwrap_or((room * if reads.is_some() { 0.24 } else { 0.42 }).max(120.0).min(if room >= 280.0 { room - 200.0 } else { f32::MAX })) } else { 0.0 };
        let found = if reads.is_some() { user("found").unwrap_or(((room - folder) * 0.55).min(room - folder - 200.0).max(120.0)) } else { 0.0 };
        let name = user("name").unwrap_or((room - found - folder).max(200.0));

        let mut v = vec![ColSpec { id: "name", label: tx("Name"), sort: Some(SortKey::Name), w: name }];
        if reads.is_some() {
            v.push(ColSpec { id: "found", label: tx("Found in the text"), sort: None, w: found });
        }
        if folders {
            v.push(ColSpec { id: "folder", label: tx("Folder"), sort: None, w: folder });
        }
        if status_w > 0.0 {
            v.push(ColSpec { id: "status", label: tx("Status"), sort: None, w: status_w });
        }
        v.push(ColSpec { id: "modified", label: tx("Date modified"), sort: Some(SortKey::Modified), w: modified });
        // what the list is sorted by has to be there to see
        if t.sort == SortKey::Created && !search {
            v.push(ColSpec { id: "created", label: tx("Date created"), sort: Some(SortKey::Created), w: user("created").unwrap_or(140.0) });
        }
        if t.sort == SortKey::Extension && !search {
            v.push(ColSpec { id: "ext", label: tx("Extension"), sort: Some(SortKey::Extension), w: user("ext").unwrap_or(84.0) });
        }
        if !search {
            v.push(ColSpec { id: "type", label: tx("Type"), sort: Some(SortKey::Type), w: ty });
        }
        v.push(ColSpec { id: "size", label: tx("Size"), sort: Some(SortKey::Size), w: size });
        v.extend(commits);
        v
    }

    /// (widest, average) width the Type column needs for this folder, padding included.
    fn type_widths(&self, ui: &Ui, t: &Tab) -> (f32, f32) {
        let (mut max_w, mut sum, mut count) = (0.0f32, 0.0f32, 0usize);
        for (ext, is_dir, n) in &t.type_stats {
            let w = text_w(ui, &self.type_name(ext, *is_dir), cell()) + 24.0;
            max_w = max_w.max(w);
            sum += w * *n as f32;
            count += n;
        }
        if count == 0 {
            return (150.0, 150.0);
        }
        (max_w.min(420.0), (sum / count as f32).min(420.0))
    }

    /// The width that shows every entry of column `id` in full (double-click on its right edge).
    fn fit_width(&mut self, ui: &Ui, t: &Tab, id: &str) -> f32 {
        let n = self.row_count(t);
        // long lists: an even sample across all of it, as building every row of a huge folder holds up the window
        // (the longest names are found by length first)
        const SAMPLE: usize = 5000;
        let mut rows = if n <= SAMPLE { self.rows(t, 0..n) } else { (0..SAMPLE).flat_map(|k| self.rows(t, k * n / SAMPLE..k * n / SAMPLE + 1)).collect() };
        // and in a folder the longest names too, found without building rows
        if !t.searching() && n > SAMPLE {
            let mut longest: Vec<usize> = (0..n).collect();
            longest.select_nth_unstable_by_key(300, |&i| std::cmp::Reverse(t.view.get(i).and_then(|&e| t.entries.get(e as usize)).map_or(0, |e| e.name.len())));
            rows.extend(longest[..300].iter().flat_map(|&i| self.rows(t, i..i + 1)));
        }
        let widest = |mut texts: Vec<String>, size: f32| -> f32 {
            texts.sort_by_key(|s| std::cmp::Reverse(s.chars().count()));
            texts.truncate(300);
            texts.iter().map(|s| text_w(ui, s, size)).fold(0.0, f32::max)
        };
        match id {
            "name" => 40.0 + widest(rows.iter().map(|r| display_name(r, self.settings.show_ext)).collect(), 13.5) + 8.0,
            // a whole line of text can be wider than any screen
            "found" => (8.0 + widest(t.search.iter().flat_map(|s| (0..n.min(SAMPLE)).filter_map(|i| s.found(i))).map(|f| f.short()).collect(), cell()) + 18.0).min(700.0),
            "folder" => 8.0 + widest(rows.iter().filter_map(|r| r.folder.clone()).collect(), cell()) + 18.0,
            "modified" => widest(rows.iter().map(|r| fmt_filetime(r.mtime)).collect(), cell()) + 24.0,
            "created" => widest(rows.iter().map(|r| fmt_filetime(r.ctime)).collect(), cell()) + 24.0,
            "ext" => widest(rows.iter().map(|r| r.ext.clone()).collect(), cell()) + 24.0,
            "type" => widest(rows.iter().map(|r| self.type_name(&r.ext, r.is_dir)).collect(), cell()) + 24.0,
            "size" => {
                let sizes = rows
                    .iter()
                    .map(|r| if r.is_dir { self.sizer.known(&r.path).map(fmt_size).unwrap_or_default() } else { fmt_size(r.size) })
                    .collect();
                widest(sizes, cell()) + 26.0
            }
            "gitmsg" | "gitwho" | "gitdate" => (widest(rows.iter().map(|r| self.git_known(&r.path, id)).collect(), cell()) + 24.0).min(700.0),
            _ => 60.0,
        }
        .max(48.0)
    }

    /// The column titles. Click a title to sort; drag the line at a column's right edge to
    /// resize it, or double-click that line to fit the column to its longest entry.
    fn header(&mut self, ui: &mut Ui, t: &mut Tab, cols: &[ColSpec], hoff: f32) {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), by_look(30.0, 28.0)), Sense::hover());
        // the titles end where the rows below them do
        let sight = in_sight(rect.x_range());
        let painter = ui.painter_at(Rect::from_x_y_ranges(sight, rect.y_range()));
        if !own() {
            painter.line_segment([rect.left_bottom(), rect.right_bottom()], Stroke::new(1.0_f32, LINE()));
        }
        let mut x = rect.left() + COL_LEFT - hoff;
        let mut edges = Vec::new();
        // a press on (or right next to) a column edge resizes; it must never also sort
        let edge_xs: Vec<f32> = cols.iter().scan(x, |ex, c| { *ex += c.w; Some(*ex) }).collect();
        let near_edge = ui.input(|i| i.pointer.press_origin().or(i.pointer.interact_pos())).is_some_and(|p| edge_xs.iter().any(|ex| (p.x - ex).abs() <= 7.0));
        for (i, c) in cols.iter().enumerate() {
            let r = Rect::from_min_size(pos2(x, rect.top()), vec2(c.w, rect.height()));
            let visible = r.shrink2(vec2(6.0, 0.0)).intersect(Rect::from_x_y_ranges(sight, rect.y_range()));
            if visible.width() > 1.0 {
                let resp = ui.interact(visible, ui.scope_id().with(("hdr", c.id)), if c.sort.is_some() { Sense::click() } else { Sense::hover() });
                if resp.hovered() && c.sort.is_some() {
                    painter.rect_filled(r.shrink(2.0).intersect(Rect::from_x_y_ranges(sight, rect.y_range())), CornerRadius::same(R_ROW()), by_look(HOVER(), ROW_HOVER()));
                }
                let sorted = c.sort == Some(t.sort);
                let end = sight.max - TEXT_END;
                let room = (end - r.left() - 8.0 - if sorted { 16.0 } else { 0.0 }).min(c.w - 24.0);
                let Some(label) = cell_text(ui, tr(c.label), FontId::proportional(by_look(12.5, 12.0)), DIM(), room) else {
                    x += c.w;
                    edges.push((c.id, c.w, x));
                    continue;
                };
                // the arrow stands beside the title, or above numbers, which are on the right, before it
                let numbers = own() && c.id == "size";
                let x = if numbers { (r.right() - 12.0).min(end) - r.left() - label.size().x } else { 8.0 };
                let after = if numbers { x - 6.0 } else { x + label.size().x + 16.0 };
                painter.galley(r.left_center() + vec2(x, -label.size().y / 2.0), label, DIM());
                focus_ring(ui, visible, R_ROW(), &resp);
                if let Some(k) = c.sort {
                    if t.sort == k {
                        let caret = if t.asc { I_CHEV_U } else { I_CHEV_D };
                        let at = if own() { pos2(r.left() + after, r.center().y) } else { r.right_center() - vec2(10.0, 0.0) };
                        let w = painter.layout_no_wrap(ic(caret).to_string(), icon_font(9.0), DIM()).size().x;
                        live::on(&resp, || letter(&painter, at - vec2(w / 2.0, 0.0), caret, 9.0, DIM()));
                    }
                    if resp.clicked() && !near_edge {
                        let mut s = t.spec();
                        if s.key == k {
                            s.asc = !s.asc;
                        } else {
                            s.key = k;
                            s.asc = k.starts_ascending();
                        }
                        self.set_sort(t, s);
                    }
                }
            }
            if i > 0 && !own() {
                painter.line_segment([pos2(x, rect.top() + 8.0), pos2(x, rect.bottom() - 8.0)], Stroke::new(1.0_f32, LINE()));
            }
            x += c.w;
            edges.push((c.id, c.w, x));
        }
        if self.in_git(t) {
            self.git_column_menu(ui, rect);
        }
        if self.fit_columns.take_if(|id| *id == t.id).is_some() {
            for (id, ..) in &edges {
                let fit = self.fit_width(ui, t, id);
                self.settings.col_w.insert(id.to_string(), fit);
            }
            self.save_settings();
        }
        // resize handles on each column's right edge (registered last, so they win over the titles)
        for (id, w, ex) in edges {
            let h = Rect::from_center_size(pos2(ex, rect.center().y), vec2(10.0, rect.height()));
            if !rect.contains(h.center()) {
                continue;
            }
            let resp = ui.interact(h, ui.scope_id().with(("coledge", id)), Sense::click_and_drag());
            let active = resp.hovered() || resp.dragged();
            if active {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeColumn);
                painter.line_segment([pos2(ex, rect.top() + 4.0), pos2(ex, rect.bottom() - 4.0)], Stroke::new(2.0_f32, ACCENT()));
            }
            let min = if id == "name" { 90.0 } else { 40.0 };
            if resp.dragged() {
                let nw = ((w + resp.drag_delta().x) / self.settings.zoom()).max(min);
                self.settings.col_w.insert(id.to_string(), nw);
            }
            if resp.drag_stopped() {
                self.save_settings();
            }
            if resp.double_clicked() {
                let fit = self.fit_width(ui, t, id);
                self.settings.col_w.insert(id.to_string(), fit);
                self.save_settings();
            }
            let tip = if id == "name" { tr("Drag to resize, or double-click to fit the longest name") } else { tr("Drag to resize, or double-click to fit the longest entry") };
            let _ = resp.on_hover_text(tip);
        }
    }

    /// What there is to say when there's nothing to list. True if that's the whole page.
    fn empty_or_error(&mut self, ui: &mut Ui, t: &Tab) -> bool {
        if t.search.is_none() {
            if let Some(e) = t.error.clone() {
                self.failure_page(ui, t, &e);
                return true;
            }
            if t.loading && t.entries.is_empty() && self.loading_page(ui, t) {
                return true;
            }
        }
        let busy = t.waits() || t.search.as_ref().is_some_and(|s| s.busy());
        if self.row_count(t) == 0 && !busy {
            ui.add_space(40.0);
            let hidden_by_filter = t.filtered() && t.shown_of > 0 && t.query.is_empty();
            ui.vertical_centered(|ui| {
                if hidden_by_filter {
                    ui.label(egui::RichText::new(trn!(t.shown_of, "The filter is hiding the only item in this folder.", "The filter is hiding all {n} items in this folder.")).color(DIM()));
                    ui.add_space(8.0);
                    if action_button(ui, tr("Clear filter"), false).clicked() {
                        self.acts.push(Act::ClearFilter);
                    }
                } else {
                    let msg = if self.searches_server(t) && Query::parse(&t.query, false).reads() && !self.switches(t).regex {
                        tr("Files on a server aren't looked into, only their names are searched. Copy them to this PC to search inside them.")
                    } else if t.searching() || !t.query.is_empty() {
                        tr("No items match your search.")
                    } else if let Some(p) = self.picker.as_ref().filter(|_| !t.entries.is_empty()) {
                        // a dialog, which has no View menu, and leaves out what the app can't use
                        let (hidden, dotfiles) = (self.settings.show_hidden, self.settings.hides_dotfiles());
                        p.why_empty(t.entries.iter().any(|e| listing::is_visible(e.hidden(), e.is_dotfile(), hidden, dotfiles) && !p.shows(&e.name, e.is_dir)))
                    } else if !t.entries.is_empty() {
                        tr("Everything in this folder is hidden. The View menu can show hidden items and dotfiles.")
                    } else {
                        tr("This folder is empty.")
                    };
                    ui.label(egui::RichText::new(msg).color(DIM()));
                }
            });
        }
        false
    }

    /// While a folder hasn't said anything yet. Nothing at all for the moment a local one takes, which would only flash.
    fn loading_page(&mut self, ui: &mut Ui, t: &Tab) -> bool {
        let Some(p) = t.dir() else { return false };
        let waited = t.load_start.elapsed();
        let network = fsx::is_network_path(p);
        if !network && waited < Duration::from_millis(250) {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
            return true;
        }
        ui.ctx().request_repaint_after(Duration::from_millis(250));
        let title = match self.remote_of(p) {
            Some(r) if network => trf!("Connecting to {place}…", place = r),
            _ => trf!("Opening {place}…", place = t.loc.title()),
        };
        page_column(ui, |ui| {
            ui.add(egui::Spinner::new().size(30.0).color(ACCENT()));
            ui.add_space(14.0);
            ui.add(egui::Label::new(egui::RichText::new(title).size(16.0).color(TEXT())).wrap());
            if waited >= Duration::from_secs(2) {
                ui.add_space(6.0);
                ui.label(egui::RichText::new(trf!("{s} s so far. A server that doesn't answer can take a minute or more to give up.", s = waited.as_secs())).size(12.5).color(DIM()));
                ui.add_space(14.0);
                if action_button(ui, tr("Cancel"), false).clicked() {
                    self.acts.push(Act::CancelLoad);
                }
            }
        });
        true
    }

    /// Why the folder can't be shown, in words, and what can be done about it.
    fn failure_page(&mut self, ui: &mut Ui, t: &Tab, e: &FolderError) {
        let Some(p) = t.dir().map(Path::to_path_buf) else { return };
        let remote = self.remote_of(&p);
        let place = remote.clone().unwrap_or_else(|| p.display().to_string());
        let server = place.trim_start_matches('\\').split('\\').next().unwrap_or("").to_string();
        let share = place.trim_start_matches('\\').split('\\').nth(1).unwrap_or("").to_string();
        let letter = self.drive_for(&p).filter(|d| d.kind == DriveKind::Network).map(|d| d.letter);
        let network = remote.is_some();
        // one Daleris speaks to itself: the system has no part in it, and what's in the way is asked in a dialog
        let far = fsx::is_remote(&p);
        let host = if server.is_empty() || far { place.clone() } else { format!("\\\\{server}") };
        // other drives on the same server, which is where another account's connection usually is
        let same_server: Vec<String> = self
            .drives
            .iter()
            .filter(|d| Some(d.letter) != letter && !d.disconnected && d.remote.as_deref().is_some_and(|r| !server.is_empty() && r.trim_start_matches('\\').split('\\').next().is_some_and(|s| s.eq_ignore_ascii_case(&server))))
            .map(|d| format!("{}:", d.letter))
            .collect();
        let unc = format!("\\\\{server}");
        let (title, body) = match e.kind {
            FailKind::Unreachable => (trf!("Can't reach {host}", host = host), tr("The server isn't answering. It may be switched off, or this PC may not be on its network or VPN.").to_string()),
            FailKind::ShareMissing => (trf!("{server} has no share called {share}", server = unc, share = share), tr("The server answered, but this share isn't there. It may have been renamed or removed.").to_string()),
            FailKind::SignIn if far => (trf!("Sign in to {host}", host = host), e.detail.clone()),
            FailKind::AccessDenied if network && !far =>(tr("You don't have access to this folder").to_string(), trf!("{host} knows your account, but doesn't let it into this folder. Someone with rights to it can let you in, or you can sign in with another account.", host = host)),
            FailKind::AccessDenied => (tr("You don't have access to this folder").to_string(), tr("Your account isn't allowed to open it.").to_string()),
            FailKind::SignIn => (trf!("{host} didn't accept the sign-in", host = host), tr("The user name or password Windows tried for it is wrong, or has changed since it was saved. Sign in again with the right one.").to_string()),
            FailKind::Unproven => (trf!("Can't be sure of {host}", host = host), e.detail.clone()),
            FailKind::PasswordExpired => (trf!("The password for {host} has expired", host = host), tr("Change it first: on a PC in the same domain, press Ctrl+Alt+Del and choose Change a password. Then sign in again.").to_string()),
            FailKind::AccountLocked => (tr("The account is locked").to_string(), trf!("{host} locked or switched off the account Windows tried, often after too many wrong passwords. Ask whoever runs it, or wait until it unlocks.", host = host)),
            FailKind::OtherUser => (
                trf!("Connected to {host} as someone else already", host = host),
                match same_server.as_slice() {
                    [] => tr("Windows uses one account per server at a time, and this PC is connected to it with another one. Close that connection first, or reach the server by another of its names, such as its IP address. Windows's saved passwords may also hold more than one account for it.").to_string(),
                    [one] => trf!("Windows uses one account per server at a time, and this PC is connected to it with another one, through drive {drive}. Close that connection first, or reach the server by another of its names, such as its IP address. Windows's saved passwords may also hold more than one account for it.", drive = one),
                    more => {
                        let drives = more.join(", ");
                        trf!("Windows uses one account per server at a time, and this PC is connected to it with another one, through drives {drives}. Close that connection first, or reach the server by another of its names, such as its IP address. Windows's saved passwords may also hold more than one account for it.", drives = drives)
                    }
                },
            ),
            // the drive may be gone from the list already, and a \\server\share path has no letter at all
            FailKind::Disconnected => match letter.or_else(|| drive_letter_of(&p)) {
                Some(letter) => (trf!("Drive {letter}: isn't connected", letter = letter), trf!("It points to {place}, which isn't connected right now. Connecting it may ask for a password.", place = place)),
                None => (trf!("{place} isn't connected", place = place), tr("The connection to it was closed. Connecting again may ask for a password.").to_string()),
            },
            FailKind::NotFound => (tr("This folder isn't there any more").to_string(), tr("It may have been moved, renamed or deleted.").to_string()),
            FailKind::NotReady => (tr("This drive isn't ready").to_string(), tr("There may be no disk in it, or it may be locked.").to_string()),
            FailKind::Locked => (
                match self.drive_for(&p) {
                    Some(d) => trf!("{drive} is locked by BitLocker", drive = d.title()),
                    None => tr("This drive is locked by BitLocker").to_string(),
                },
                tr("Unlock it with its password or recovery key, and it opens here.").to_string(),
            ),
            FailKind::Password => (trf!("{name} is locked", name = ops::file_name(&p)), tr("Even the names of what's in it need its password.").to_string()),
            FailKind::Cancelled if network => (tr("Stopped connecting").to_string(), trf!("You stopped waiting for {place}.", place = place)),
            FailKind::Cancelled => (tr("Stopped opening this folder").to_string(), String::new()),
            FailKind::Other if crate::archive::of(&p).is_some() => (tr("This archive can't be opened").to_string(), String::new()),
            FailKind::Other => (tr("This folder can't be opened").to_string(), String::new()),
        };
        let said = body == e.detail;
        let sign_in_trouble = matches!(e.kind, FailKind::SignIn | FailKind::PasswordExpired | FailKind::AccountLocked | FailKind::OtherUser);
        // a mapped drive connects again; a share, mapped or not, can be signed in to with another account
        let sign_in = network && !far && matches!(e.kind, FailKind::SignIn | FailKind::PasswordExpired | FailKind::AccountLocked | FailKind::AccessDenied);
        let reconnect = (letter.is_some() && matches!(e.kind, FailKind::Disconnected | FailKind::Unreachable)) || sign_in;
        page_column(ui, |ui| {
            let (r, _) = ui.allocate_exact_size(vec2(44.0, 44.0), Sense::hover());
            let col = if e.kind == FailKind::Cancelled { DIM() } else { WARN() };
            ui.painter().circle_stroke(r.center(), 20.0, Stroke::new(2.0_f32, col));
            ui.painter().text(r.center(), Align2::CENTER_CENTER, if e.kind == FailKind::Cancelled { "×" } else { "!" }, FontId::proportional(24.0), col);
            ui.add_space(12.0);
            ui.add(egui::Label::new(egui::RichText::new(title).size(17.0).color(TEXT())).wrap());
            if !body.is_empty() {
                ui.add_space(6.0);
                ui.add(egui::Label::new(egui::RichText::new(body).color(DIM())).wrap());
            }
            ui.add_space(16.0);
            ui.horizontal_wrapped(|ui| {
                // centred by hand, as a wrapping row always starts at the left
                let reconnecting = t.reconnecting;
                // each says what it does, as "reconnect" and "retry" alone don't
                let mut buttons: Vec<(&str, Act, bool, String)> = Vec::new();
                if e.kind == FailKind::Password {
                    buttons.push((tr("Enter password"), Act::Unseal, true, String::new()));
                }
                if e.kind == FailKind::Locked {
                    let root = p.ancestors().last().unwrap_or(&p).to_path_buf();
                    buttons.push((tr("Unlock"), Act::Unlock(root), true, tr("Asks for the drive's BitLocker password or recovery key, as File Explorer does").into()));
                }
                if reconnect && !reconnecting {
                    if sign_in {
                        buttons.push((tr("Sign in"), Act::Reconnect, true, trf!("Asks for a user name and password for {host}, and connects with them", host = host)));
                    } else {
                        let tip = match letter {
                            Some(l) => trf!("Connects drive {letter}: to {place} again. Windows asks for a password if it needs one", letter = l, place = place),
                            None => trf!("Connects the drive to {place} again. Windows asks for a password if it needs one", place = place),
                        };
                        buttons.push((tr("Connect"), Act::Reconnect, e.kind == FailKind::Disconnected, tip));
                    }
                }
                if far && e.kind == FailKind::SignIn {
                    buttons.push((tr("Sign in"), Act::AskServer, true, String::new()));
                }
                if far && e.kind == FailKind::Unproven {
                    buttons.push((tr("Check the server"), Act::AskServer, true, tr("Shows by what the server says who it is").into()));
                }
                if cfg!(windows) && sign_in_trouble && !far {
                    buttons.push((tr("Saved passwords"), Act::CredentialManager, buttons.is_empty(), trf!("Opens Credential Manager, where Windows keeps the accounts and passwords it uses for {host}, to correct or remove them", host = host)));
                }
                let primary = buttons.is_empty();
                buttons.push((tr("Try again"), Act::Retry, primary, tr("Looks at the folder again, without connecting or signing in").into()));
                if !t.back.is_empty() {
                    buttons.push((tr("Back"), Act::Back, false, tr("Goes back to the last place you were").into()));
                }
                // a server that isn't there is no reason to go up, or to This PC: Back, or another tab, is where to go
                let up_helps = fsx::parent_of(&p).is_some() && if network { matches!(e.kind, FailKind::AccessDenied | FailKind::NotFound) } else { !matches!(e.kind, FailKind::Unreachable | FailKind::Disconnected) };
                if up_helps {
                    buttons.push((tr("Go up"), Act::Up, false, tr("Opens the folder this one is in").into()));
                } else if !network {
                    buttons.push((tr("This PC"), Act::Navigate(Loc::ThisPc), false, tr("Shows your drives").into()));
                }
                let widths: f32 = buttons.iter().map(|(l, ..)| ui.fonts_mut(|f| f.layout_no_wrap(l.to_string(), FontId::proportional(13.5), TEXT()).size().x).max(64.0) + 32.0 + 8.0).sum();
                ui.add_space(((ui.available_width() - widths) / 2.0).max(0.0));
                for (label, act, primary, tip) in buttons {
                    if action_button(ui, label, primary).on_hover_text(tip).clicked() {
                        self.acts.push(act);
                    }
                }
            });
            if reconnect && t.reconnecting {
                ui.add_space(6.0);
                ui.label(egui::RichText::new(tr("Reconnecting…")).size(12.5).color(DIM()));
            }
            ui.add_space(10.0);
            if e.may_recover() {
                let note = if t.loading { tr("Checking again…") } else { tr("Daleris keeps trying, and opens the folder as soon as it answers.") };
                ui.label(egui::RichText::new(note).size(12.0).color(FAINT()));
            }
            if !e.detail.is_empty() && !said {
                ui.add_space(2.0);
                ui.add(egui::Label::new(egui::RichText::new(format!("{}
{}", fsx::readable(&p), e.detail)).size(11.5).color(FAINT())).wrap());
            }
        });
    }

    /// Over the list: what's shown may no longer be true.
    fn stalled_banner(&mut self, ui: &mut Ui, t: &Tab) {
        let refreshing = t.refreshing && t.load_start.elapsed() >= Duration::from_secs(2);
        if !t.stalled && !refreshing {
            return;
        }
        ui.ctx().request_repaint_after(Duration::from_millis(500));
        let Some(p) = t.dir() else { return };
        let place = self.remote_of(p).unwrap_or_else(|| t.loc.title());
        egui::Frame::new().fill(CONTROL()).inner_margin(egui::Margin::symmetric(12, 6)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(14.0).color(WARN()));
                ui.label(egui::RichText::new(trf!("{place} isn't answering. What's shown here may be out of date.", place = place)).size(12.5).color(TEXT()));
                if refreshing && ui.small_button(tr("Stop waiting")).clicked() {
                    self.acts.push(Act::CancelLoad);
                }
            });
        });
    }

    pub(super) fn details(&mut self, ui: &mut Ui, t: &mut Tab) {
        // the list's parts have nothing to do on a page that says why there's no list
        if t.search.is_none() && (t.error.is_some() || (t.loading && t.entries.is_empty())) {
            self.empty_or_error(ui, t);
            return;
        }
        self.stalled_banner(ui, t);
        // in Daleris's own look a row begins where the one before ends
        ui.spacing_mut().item_spacing.y = by_look(ui.spacing().item_spacing.y, 0.0);
        let full = ui.available_width();
        let cols = self.columns(ui, t, full);
        let total = COL_LEFT + cols.iter().map(|c| c.w).sum::<f32>() + col_right();
        let content_w = total.max(full);
        // the header follows the list when it is scrolled sideways
        let hkey = egui::Id::unique(("hscroll", t.id));
        let hoff = ui.ctx().memory(|m| m.data.get_temp::<f32>(hkey)).unwrap_or(0.0).clamp(0.0, (content_w - full).max(0.0));
        self.header(ui, t, &cols, hoff);
        if self.empty_or_error(ui, t) {
            return;
        }
        let bg = self.background_claim(ui, t);
        let n = self.row_count(t);
        let row_h = self.settings.row_h();
        let z = self.settings.zoom();
        // no drag-to-scroll: it would cover the empty space once the list can scroll, and swallow its clicks
        let mut sa = egui::ScrollArea::both().auto_shrink([false, false]).scroll_source(egui::scroll_area::ScrollSource { drag: egui::scroll_area::DragScroll::Never, ..Default::default() }).id_salt(("list", t.id));
        if own() {
            // the bars end where the round corners of the sheet begin
            sa = sa.scroll_bar_rect(ui.available_rect_before_wrap().shrink2(vec2(6.0, 0.0)));
        }
        let mem_id = egui::Id::unique(("scroll", t.id));
        if let Some(y) = ui.ctx().memory_mut(|m| m.data.remove_temp::<f32>(band_scroll_id(t))) {
            sa = sa.vertical_scroll_offset(y);
        }
        if let Some(i) = t.scroll_to.take() {
            let offset = ui.ctx().memory(|m| m.data.get_temp::<f32>(mem_id)).unwrap_or(0.0);
            // show_rows puts the spacing between rows too, and the horizontal scrollbar takes from the height
            let step = row_h + ui.spacing().item_spacing.y;
            let view_h = ui.available_height() - ui.spacing().scroll.bar_width;
            let y = i as f32 * step;
            if i == 0 {
                sa = sa.vertical_scroll_offset(0.0);
            } else if y < offset {
                sa = sa.vertical_scroll_offset(y);
            } else if y + row_h > offset + view_h - 4.0 {
                sa = sa.vertical_scroll_offset(y + row_h - view_h + 4.0);
            }
        }
        let git = self.git_rows(t).filter(|_| self.settings.git_marks);
        let highlight: Vec<String> = t.search.as_ref().map(|s| s.highlight().to_vec()).unwrap_or_default();
        // one spare line at the end, so even a full folder has empty space to right-click
        let out = sa.show_rows(ui, row_h, n + 1, |ui, range| {
            let mut naming = None;
            let start = range.start.min(n);
            let rows = self.rows(t, start..range.end.min(n));
            // a row is as wide as what's in sight of it, so that it has its round ends there
            let sight = ui.clip_rect().x_range();
            // the chosen one under the pointer, which keeps its light while it becomes that
            let mut pointed = egui::layers::ShapeIdx(0);
            if own() {
                // chosen rows below each other are one box. Their places count from the list's start, as scrolling moves none
                let is = |r: &Row| t.sel.contains(&r.key);
                let line = |k: usize| egui::Rangef::new((start + k) as f32 * row_h, (start + k + 1) as f32 * row_h);
                let pieces: Vec<fused::Piece> = rows.iter().enumerate().map(|(k, r)| fused::Piece { key: egui::Id::unique(&r.key).value(), at: line(k), on: is(r), joins: true }).collect();
                let (top, end) = (ui.cursor().min, line(rows.len()).min);
                pointed = ui.painter().add(egui::Shape::Noop);
                for mut s in fused::fused(ui.ctx(), egui::Id::unique(("chosen-rows", t.id, row_h.to_bits())), &pieces) {
                    // it goes on out of sight
                    if s.at.min <= line(0).min && start > 0 && self.rows(t, start - 1..start).first().is_some_and(is) {
                        s.at.min -= 20.0;
                    }
                    if s.at.max >= end && start + rows.len() < n && self.rows(t, start + rows.len()..start + rows.len() + 1).first().is_some_and(is) {
                        s.at.max += 20.0;
                    }
                    let block = Rect::from_x_y_ranges((top.x + 8.0).max(sight.min + 8.0)..=(top.x + content_w - 8.0).min(sight.max - 8.0), s.at.min - line(0).min + top.y..=s.at.max - line(0).min + top.y);
                    ui.painter().rect_filled(block, CornerRadius::same(R_ROW()), ROW_SEL().gamma_multiply(s.there));
                }
            }
            for (k, row) in rows.into_iter().enumerate() {
                let i = start + k;
                let (rect, resp) = ui.allocate_exact_size(vec2(content_w, row_h), Sense::click_and_drag());
                let selected = t.sel.contains(&row.key);
                let drop_target = row.is_dir && resp.dnd_hover_payload::<DragFiles>().is_some();
                let mut inner = rect.shrink2(by_look(vec2(6.0, 1.0), vec2(8.0, 0.0)));
                if own() {
                    (inner.min.x, inner.max.x) = (inner.left().max(sight.min + 8.0), inner.right().min(sight.max - 8.0));
                }
                let bg = if selected && own() {
                    if resp.hovered() {
                        ui.painter().set(pointed, egui::Shape::rect_filled(inner, CornerRadius::same(R_ROW()), ROW_HOVER()));
                    }
                    None
                } else if selected {
                    Some(if t.cursor == Some(i) { ROW_CURSOR() } else { ROW_SEL() })
                } else if resp.hovered() || drop_target {
                    Some(ROW_HOVER())
                } else {
                    None
                };
                if let Some(c) = bg {
                    ui.painter().rect_filled(inner, CornerRadius::same(R_ROW()), c);
                    if selected {
                        glass::rim(ui.painter(), inner, R_ROW());
                    }
                }
                if drop_target {
                    let ok = self.drop_look(ui.ctx(), &row.path);
                    drop_mark(ui.painter(), inner, R_ROW(), ok);
                }
                // what's in the row ends within its box as well
                let end = in_sight(sight).max - TEXT_END;
                let whole_clip = ui.clip_rect();
                if own() {
                    ui.set_clip_rect(Rect::from_x_y_ranges(inner.x_range(), whole_clip.y_range()).intersect(whole_clip));
                }
                let cy = rect.center().y;
                let mut x = rect.left() + COL_LEFT;
                // the icon and the name: where an item is picked up, and clicked again to rename it
                let mut name_rect = Rect::from_min_size(pos2(x, rect.top()), vec2(36.0 * z, row_h));
                for c in &cols {
                    let w = c.w;
                    match c.id {
                        "name" => {
                            let icon = Rect::from_center_size(pos2(x + 17.0 * z, cy), vec2(18.0, 18.0) * z);
                            if t.cursor == Some(i) {
                                self.cursor_pic = Some((ui.ctx().cumulative_pass_nr(), icon));
                            }
                            self.in_hand = selected || resp.hovered();
                            let mark = git.as_ref().map_or(0, |g| g.mark(&row.path));
                            let faint = mark & crate::git::IGNORED != 0;
                            self.draw_icon(ui, icon, &row.path, &row.ext, row.is_dir, if faint { row.attrs | fsx::A_HIDDEN } else { row.attrs });
                            self.in_hand = false;
                            if let Some(g) = &git {
                                self.draw_git(ui, g, &row.path, mark, icon.left_bottom() + vec2(1.0, -2.5), icon.expand2(vec2(6.0, 4.0)));
                            }
                            // on its way here, away or being copied: a ring and a badge on its icon; pointing at it says more
                            let transit = self.transit(t, &row.path);
                            if let Some(tr) = &transit {
                                tr.draw(ui, icon);
                            }
                            let tx = x + 36.0 * z;
                            let name_col = match &transit {
                                Some(tr) => tr.text(),
                                None if faint || row.attrs & fsx::A_HIDDEN != 0 => DIM(),
                                None => TEXT(),
                            };
                            let shown = display_name(&row, self.settings.show_ext);
                            if t.rename.as_ref().is_some_and(|r| r.key == row.key) {
                                // within the row's own colour, whatever its height
                                let end = (tx - 4.0 + (w - 40.0 * z).max(60.0)).max(ui.clip_rect().right().min(inner.right()) - 4.0);
                                naming = Some((row.is_dir, Rect::from_x_y_ranges(tx - 4.0..=end, inner.shrink(1.0).y_range())));
                            } else {
                                // who has it open, at the end of the name's column, and the name in what's left
                                let openers = self.openers(t, &row.path);
                                let face = (row_h - 6.0).clamp(14.0, 22.0 * z.max(1.0));
                                let last = (x + w - 10.0).min(end);
                                let taken = self.draw_openers(ui, &openers, last, cy, face);
                                let room = (last + 2.0 - tx) - if taken > 0.0 { taken + 10.0 } else { 0.0 };
                                let g = if highlight.is_empty() {
                                    truncated(ui, &shown, FontId::proportional(13.5 * z), name_col, room)
                                } else {
                                    highlighted(ui, &shown, &highlight, room, 13.5 * z)
                                };
                                name_rect = Rect::from_min_max(pos2(x, rect.top()), pos2(tx + g.size().x + 6.0, rect.bottom()));
                                ui.painter().galley(pos2(tx, cy - g.size().y / 2.0), g, name_col);
                            }
                        }
                        "found" => {
                            let found = t.search.as_ref().and_then(|s| s.found(i));
                            if let Some(f) = found {
                                let g = highlighted(ui, &f.short(), &[f.marked().to_lowercase()], (w - 16.0).min(end - x - 8.0), cell() * z);
                                ui.painter().galley(pos2(x + 8.0, cy - g.size().y / 2.0), g, TEXT());
                            }
                            if ui.rect_contains_pointer(Rect::from_min_size(pos2(x, rect.top()), vec2(w, row_h))) {
                                resp.clone().on_hover_ui_at_pointer(|ui| found_tip(ui, found, row.folder.as_deref()));
                            }
                        }
                        "folder" => {
                            if let Some(f) = &row.folder {
                                if let Some(g) = cell_text(ui, f, FontId::proportional(cell() * z), DIM(), (w - 16.0).min(end - x - 8.0)) {
                                    ui.painter().galley(pos2(x + 8.0, cy - g.size().y / 2.0), g, DIM());
                                }
                            }
                        }
                        "status" => {
                            let st = self.cloud_of(&row.path, row.attrs, t);
                            let c = pos2(x + w / 2.0 - 10.0, cy);
                            cloud_badge(ui.painter(), c, st);
                            if st != Cloud::None && ui.rect_contains_pointer(Rect::from_center_size(c, vec2(22.0, 22.0))) {
                                egui::Tooltip::always_open(ui.ctx().clone(), ui.layer_id(), ui.scope_id().with(("cloud", i)), egui::PopupAnchor::Pointer).show(|ui| {
                                    ui.label(cloud_text(st));
                                });
                            }
                        }
                        id => {
                            let text = match id {
                                "modified" => fmt_filetime(row.mtime),
                                "created" => fmt_filetime(row.ctime),
                                "ext" => row.ext.clone(),
                                "type" => self.type_name(&row.ext, row.is_dir),
                                "size" if !row.is_dir => fmt_size(row.size),
                                // folders: the total of everything inside, counted in the background
                                "size" if self.settings.counts_size_of(&row.path) => match self.sizer.get(&row.path) {
                                    DirSize::Done(b) => fmt_size(b),
                                    DirSize::Counting(b) if b > 0 => format!("{}…", fmt_size(b)),
                                    _ => "…".into(),
                                },
                                "gitmsg" | "gitwho" | "gitdate" => self.git_cell(&row.path, id),
                                _ => String::new(),
                            };
                            // a folder still being counted is shown fainter
                            let col = if id == "size" && row.is_dir && text.ends_with('…') { FAINT() } else if own() && selected { TEXT() } else { DIM() };
                            // half a number would be another one: a size is there as a whole, or not at all
                            let size = id == "size";
                            let room = if size { (w - 12.0).min(end - x) } else { (w - 16.0).min(end - x - 8.0) };
                            if let Some(g) = cell_text(ui, &text, FontId::proportional(cell() * z), col, room).filter(|g| !size || !g.elided) {
                                let gx = if size { (x + w - 12.0).min(end) - g.size().x } else { x + 8.0 };
                                ui.painter().galley(pos2(gx, cy - g.size().y / 2.0), g, col);
                            }
                        }
                    }
                    x += w;
                }
                ui.set_clip_rect(whole_clip);
                focus_ring(ui, inner, R_ROW(), &resp);
                self.row_interact(ui, t, &resp, &row, i, name_rect, name_rect);
            }
            // over what's in the columns beside it
            if let Some((is_dir, at)) = naming {
                self.rename_field(ui, t, is_dir, at, 13.5 * z, false);
            }
        });
        let step = row_h + ui.spacing().item_spacing.y;
        (t.cols, t.lines) = (1, ((out.inner_rect.height() / step) as usize).max(1));
        if let Some(p) = self.zoomed(ui, out.inner_rect) {
            // what's under the pointer stays there
            let y = p.y - out.inner_rect.top();
            let at = (out.state.clamped_offset().y + y) / step;
            let to = at * (self.settings.row_h() + ui.spacing().item_spacing.y) - y;
            ui.ctx().memory_mut(|m| m.data.insert_temp(band_scroll_id(t), to.max(0.0)));
        }
        ui.ctx().memory_mut(|m| {
            m.data.insert_temp(mem_id, out.state.clamped_offset().y);
            m.data.insert_temp(hkey, out.state.clamped_offset().x);
        });
        // rows touched by the rectangle: those its height reaches, anywhere along them, as in Explorer's details
        let band_rows = |r: Rect| -> Vec<usize> {
            if n == 0 || r.max.y < 0.0 || r.max.x < COL_LEFT || r.min.x > total - col_right() {
                return Vec::new();
            }
            let lo = (r.min.y.max(0.0) / step) as usize;
            // the gap below a row isn't part of it
            let lo = if r.min.y > 0.0 && r.min.y - lo as f32 * step > row_h { lo + 1 } else { lo };
            let hi = ((r.max.y / step) as usize).min(n - 1);
            (lo..=hi).collect()
        };
        self.band(ui, t, &bg, &out, band_rows);
        self.background_area(ui, t, bg);
    }

    /// Ctrl with the wheel over the files, or two fingers on a touchpad, makes them larger or smaller. Where the pointer
    /// is when that changed them.
    pub(super) fn zoomed(&mut self, ui: &Ui, over: Rect) -> Option<egui::Pos2> {
        /// what one step is: a notch of the wheel, or this far on a touchpad, or this much of a pinch
        const POINTS: f32 = 40.0;
        const PINCH: f32 = 0.1;
        // the events themselves: smoothed as egui hands it on, a notch now and then came out short of a step
        let (by, at) = ui.input(|i| {
            let one = |e: &egui::Event| match e {
                egui::Event::MouseWheel { unit, delta, modifiers, .. } if modifiers.command || modifiers.ctrl => match unit {
                    egui::MouseWheelUnit::Point => delta.y / POINTS,
                    egui::MouseWheelUnit::Line => delta.y,
                    egui::MouseWheelUnit::Page => delta.y.signum(),
                },
                egui::Event::Zoom(f) => f.ln() / PINCH,
                _ => 0.0,
            };
            (i.events.iter().map(one).sum::<f32>(), i.pointer.hover_pos())
        });
        let at = at.filter(|p| by != 0.0 && over.contains(*p) && ui.rect_contains_pointer(over))?;
        // the other way starts afresh
        if self.zoom_way * by < 0.0 {
            self.zoom_way = 0.0;
        }
        self.zoom_way += by;
        let steps = self.zoom_way as i32;
        if steps == 0 {
            return None;
        }
        self.zoom_way -= steps as f32;
        // also at the largest and the smallest, where it says that this is it
        self.zoomed_at = Some(Instant::now());
        ui.ctx().request_repaint();
        if !self.settings.zoom_by(steps) {
            return None;
        }
        self.save_settings();
        ui.ctx().request_repaint();
        Some(at)
    }

    pub(super) fn grid(&mut self, ui: &mut Ui, t: &mut Tab) {
        if self.empty_or_error(ui, t) {
            return;
        }
        self.stalled_banner(ui, t);
        ui.spacing_mut().item_spacing.y = by_look(ui.spacing().item_spacing.y, 0.0);
        let bg = self.background_claim(ui, t);
        // while the preview comes or goes, the tiles are at their last places already
        let full = ui.available_width() + self.list_settles;
        let z = self.settings.zoom();
        let (tile_w, tile_h) = tile_size(z);
        let cols = ((full - by_look(16.0, 13.0)) / tile_w).floor().max(1.0) as usize;
        let n = self.row_count(t);
        let lines = n.div_ceil(cols);
        let mut sa = egui::ScrollArea::vertical().auto_shrink([false, false]).scroll_source(egui::scroll_area::ScrollSource { drag: egui::scroll_area::DragScroll::Never, ..Default::default() }).id_salt(("grid", t.id));
        if own() {
            // the bars end where the round corners of the sheet begin
            sa = sa.scroll_bar_rect(ui.available_rect_before_wrap().shrink2(vec2(6.0, 0.0)));
        }
        let mem_id = egui::Id::unique(("gscroll", t.id));
        if let Some(y) = ui.ctx().memory_mut(|m| m.data.remove_temp::<f32>(band_scroll_id(t))) {
            sa = sa.vertical_scroll_offset(y);
        }
        if let Some(i) = t.scroll_to.take() {
            let offset = ui.ctx().memory(|m| m.data.get_temp::<f32>(mem_id)).unwrap_or(0.0);
            // show_rows puts the spacing between lines too
            let y = (i / cols) as f32 * (tile_h + ui.spacing().item_spacing.y);
            let vh = ui.available_height();
            if y < offset {
                sa = sa.vertical_scroll_offset(y);
            } else if y + tile_h > offset + vh {
                sa = sa.vertical_scroll_offset(y + tile_h - vh);
            }
        }
        let git = self.git_rows(t).filter(|_| self.settings.git_marks);
        let out = sa.show_rows(ui, tile_h, lines, |ui, range| {
            // nobody waits for the previews of what was scrolled past
            let drawn = range.start * cols..range.end * cols;
            if t.drawn != drawn {
                t.drawn = drawn;
                self.drop_thumbs();
            }
            let mut naming = None;
            for line in range {
                let rows = self.rows(t, line * cols..((line + 1) * cols).min(n));
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    ui.spacing_mut().item_spacing.x = 0.0;
                    for (k, row) in rows.into_iter().enumerate() {
                        let i = line * cols + k;
                        let (rect, resp) = ui.allocate_exact_size(vec2(tile_w, tile_h), Sense::click_and_drag());
                        let inner = rect.shrink(by_look(4.0, 1.5));
                        let drop_target = row.is_dir && resp.dnd_hover_payload::<DragFiles>().is_some();
                        if t.sel.contains(&row.key) {
                            ui.painter().rect_filled(inner, CornerRadius::same(R_TILE()), ROW_SEL());
                            glass::rim(ui.painter(), inner, R_TILE());
                            if own() {
                                ui.painter().rect_stroke(inner, CornerRadius::same(R_TILE()), Stroke::new(2.0_f32, ACCENT()), StrokeKind::Inside);
                            }
                        } else if resp.hovered() || drop_target {
                            ui.painter().rect_filled(inner, CornerRadius::same(R_TILE()), ROW_HOVER());
                        }
                        if drop_target {
                            let ok = self.drop_look(ui.ctx(), &row.path);
                            drop_mark(ui.painter(), inner, R_TILE(), ok);
                        }
                        let (pad, high) = by_look((vec2(10.0, 6.0), 76.0), (vec2(8.0, 8.0), 96.0));
                        let img = Rect::from_min_size(inner.min + pad, vec2(inner.width() - 2.0 * pad.x, high * z));
                        if t.cursor == Some(i) {
                            self.cursor_pic = Some((ui.ctx().cumulative_pass_nr(), img));
                        }
                        self.in_hand = t.sel.contains(&row.key) || resp.hovered();
                        let mark = git.as_ref().map_or(0, |g| g.mark(&row.path));
                        let faint = mark & crate::git::IGNORED != 0;
                        self.draw_thumb(ui, img, &row.path, &row.ext, row.is_dir, if faint { row.attrs | fsx::A_HIDDEN } else { row.attrs }, row.mtime);
                        self.in_hand = false;
                        let transit = self.transit(t, &row.path);
                        if let Some(tr) = &transit {
                            // a small ring and badge in the picture's corner
                            tr.draw(ui, Rect::from_center_size(img.right_top() + vec2(-14.0, 14.0), vec2(16.0, 16.0)));
                        }
                        cloud_badge(ui.painter(), pos2(img.left() + 6.0, img.bottom() - 6.0), self.cloud_of(&row.path, row.attrs, t));
                        if let Some(g) = &git {
                            // on the icon's corner, as in the list
                            let icon = Rect::from_center_size(img.center(), egui::Vec2::splat(img.width().min(img.height()) * 0.8));
                            self.draw_git(ui, g, &row.path, mark, icon.left_bottom() + vec2(2.0, -5.0), icon.expand(6.0));
                        }
                        // who has it open, along the picture's top left
                        let openers = self.openers(t, &row.path);
                        if !openers.is_empty() {
                            let right = img.left() + 4.0 + openers::openers_width(openers.len(), 18.0);
                            self.draw_openers(ui, &openers, right, img.top() + 12.0, 18.0);
                        }
                        let shown = display_name(&row, self.settings.show_ext);
                        let mut job = egui::text::LayoutJob::simple(shown, FontId::proportional(by_look(12.5, 13.5)), transit.as_ref().map_or(if faint { DIM() } else { TEXT() }, |tr| tr.text()), inner.width() - 8.0);
                        job.halign = egui::Align::Center;
                        job.wrap = egui::text::TextWrapping { max_width: inner.width() - 8.0, max_rows: 2, break_anywhere: false, overflow_character: Some('…') };
                        let g = ui.fonts_mut(|f| f.layout_job(job));
                        let label = Rect::from_min_size(pos2(inner.center().x - g.size().x / 2.0, img.bottom() + 6.0), g.size()).expand(2.0);
                        if t.rename.as_ref().is_some_and(|r| r.key == row.key) {
                            naming = Some((row.is_dir, Rect::from_min_size(pos2(inner.left(), img.bottom() + 3.0), vec2(inner.width(), 24.0))));
                        } else {
                            ui.painter().galley(pos2(inner.center().x, img.bottom() + 6.0), g, TEXT());
                        }
                        if let Some(f) = t.search.as_ref().and_then(|s| s.found(i)) {
                            resp.clone().on_hover_ui_at_pointer(|ui| found_tip(ui, Some(f), row.folder.as_deref()));
                        }
                        focus_ring(ui, inner, R_TILE(), &resp);
                        self.row_interact(ui, t, &resp, &row, i, rect, label);
                    }
                });
            }
            // over the tiles below, as a long name takes more lines
            if let Some((is_dir, at)) = naming {
                self.rename_field(ui, t, is_dir, at, 12.5, true);
            }
        });
        ui.ctx().memory_mut(|m| m.data.insert_temp(mem_id, out.state.clamped_offset().y));
        (t.cols, t.lines) = (cols, ((out.inner_rect.height() / (tile_h + ui.spacing().item_spacing.y)) as usize).max(1));
        if let Some(p) = self.zoomed(ui, out.inner_rect) {
            // the line under the pointer stays there, with as many beside each other as fit now
            let gap = ui.spacing().item_spacing.y;
            let y = p.y - out.inner_rect.top();
            let first = ((out.state.clamped_offset().y + y) / (tile_h + gap)) as usize * cols;
            let (w, h) = tile_size(self.settings.zoom());
            let now = ((full - by_look(16.0, 13.0)) / w).floor().max(1.0) as usize;
            let to = (first / now) as f32 * (h + gap) - (y - h / 2.0).max(0.0);
            ui.ctx().memory_mut(|m| m.data.insert_temp(band_scroll_id(t), to.max(0.0)));
        }
        // tiles the rectangle touches
        let line_h = tile_h + ui.spacing().item_spacing.y;
        let band_tiles = |r: Rect| -> Vec<usize> {
            let mut hit = Vec::new();
            if n == 0 || r.max.y < 0.0 {
                return hit;
            }
            let first = (r.min.y.max(0.0) / line_h) as usize;
            let last = (r.max.y / line_h) as usize;
            for line in first..=last.min(lines.saturating_sub(1)) {
                for c in 0..cols {
                    let tile = Rect::from_min_size(pos2(8.0 + c as f32 * tile_w, line as f32 * line_h), vec2(tile_w, tile_h)).shrink(by_look(4.0, 1.5));
                    let i = line * cols + c;
                    if i < n && tile.intersects(r) {
                        hit.push(i);
                    }
                }
            }
            hit
        };
        self.band(ui, t, &bg, &out, band_tiles);
        self.background_area(ui, t, bg);
    }

    /// The field for an item's new name, in the place of the old one and as large as the name needs: in a row it grows to
    /// the right up to the end of `at`, and under a tile (`tile`) it takes more lines.
    fn rename_field(&mut self, ui: &mut Ui, t: &mut Tab, is_dir: bool, at: Rect, size: f32, tile: bool) {
        let Some(r) = t.rename.as_mut() else { return };
        // what's pasted can have more than one line
        r.buf.retain(|c| c != '\n' && c != '\r');
        let font = FontId::proportional(size);
        let pad = 4.0;
        let wrap = if tile { at.width() - 2.0 * pad } else { f32::INFINITY };
        let (text, line) = ui.fonts_mut(|f| (f.layout(r.buf.clone(), font.clone(), TEXT(), wrap).size(), f.row_height(&font)));
        // room for the next letter too, so the field grows before it's typed
        let w = (text.x + 2.0 * pad + size).clamp(60.0_f32.min(at.width()), at.width());
        let field = if tile { Rect::from_min_size(pos2(at.center().x - w / 2.0, at.top()), vec2(w, text.y.max(line) + 6.0)) } else { at.with_max_x(at.left() + w) };
        let line_at = if tile { field.shrink2(vec2(pad, 3.0)) } else { Rect::from_center_size(field.center(), vec2(w - 2.0 * pad, line)) };
        ui.painter().rect_filled(field, CornerRadius::same(R_ROW()), by_look(ui.visuals().text_edit_bg_color(), BG()));
        ui.painter().rect_stroke(field, CornerRadius::same(R_ROW()), Stroke::new(1.0_f32, ACCENT()), StrokeKind::Inside);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(line_at));
        child.spacing_mut().interact_size.y = 0.0;
        let edit = if tile { egui::TextEdit::multiline(&mut r.buf).desired_rows(1).return_key(None).align(Align2::CENTER_TOP) } else { egui::TextEdit::singleline(&mut r.buf) };
        let te = child.add(edit.font(font).frame(egui::Frame::NONE).margin(egui::Margin::ZERO).desired_width(line_at.width()).id_salt("rename"));
        if tile && te.has_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            te.surrender_focus();
            self.acts.push(Act::CommitRename);
            return;
        }
        if r.focus {
            te.request_focus();
            // the name without its extension is selected, like Explorer
            let all = r.buf.chars().count();
            let stem = if is_dir { all } else { r.buf.rfind('.').map(|p| r.buf[..p].chars().count()).filter(|&s| s > 0).unwrap_or(all) };
            recents::select(ui.ctx(), te.id, 0, stem);
            r.focus = false;
        }
        if te.lost_focus() {
            if ui.input(|i| i.key_pressed(Key::Escape)) {
                t.rename = None;
            } else {
                self.acts.push(Act::CommitRename);
            }
        }
    }

    /// What clicking and dragging an item does. `grab` is where it can be picked up to drag it away, or all of it
    /// once it's selected: a drag from anywhere else on it draws a selection rectangle instead, as in Explorer. A click on `name` while it's the only
    /// item selected renames it.
    #[allow(clippy::too_many_arguments)]
    fn row_interact(&mut self, ui: &Ui, t: &mut Tab, resp: &Response, row: &Row, i: usize, grab: Rect, name: Rect) {
        if self.intro.is_some() && [intro::PHOTO, intro::FOLDER].contains(&row.name.as_str()) {
            intro::spot(ui.ctx(), if row.name == intro::PHOTO { "photo" } else { "folder" }, name);
        }
        if t.cursor == Some(i) {
            self.cursor_at = Some((ui.ctx().cumulative_pass_nr(), name.left_bottom()));
        }
        if let Some(tr) = self.transit(t, &row.path) {
            // at the pointer, as under the row it sat against the sidebar
            resp.clone().on_hover_ui_at_pointer(|ui| tr.tip_ui(ui));
        }
        let mods = ui.input(|i| i.modifiers);
        let pressed_at = ui.input(|i| i.pointer.press_origin());
        if resp.clicked() {
            let only_this = t.sel.len() == 1 && t.sel.contains(&row.key);
            // not the click that brought the window to the front
            let settled = self.focused_since.is_some_and(|f| f.elapsed() > Duration::from_millis(300));
            let on_name = resp.interact_pointer_pos().or(pressed_at).is_some_and(|p| name.contains(p));
            t.rename_click = (only_this && settled && on_name && !mods.command && !mods.shift && !mods.alt && t.rename.is_none()).then(|| (row.key.clone(), Instant::now()));
        }
        if resp.double_clicked() || resp.drag_started() {
            t.rename_click = None;
        }
        if resp.drag_started() && !t.sel.contains(&row.key) && pressed_at.is_some_and(|p| !grab.contains(p)) {
            self.start_band(ui, t, pressed_at.unwrap_or_default());
            return;
        }
        if t.band.is_some() {
            return;
        }
        if resp.clicked() {
            if mods.command {
                if !t.sel.remove(&row.key) {
                    t.sel.insert(row.key.clone());
                }
                t.anchor = Some(i);
            } else if mods.shift {
                let a = t.anchor.unwrap_or(i);
                let (lo, hi) = (a.min(i), a.max(i));
                t.sel = self.rows(t, lo..hi + 1).into_iter().map(|r| r.key).collect();
            } else {
                t.sel.clear();
                t.sel.insert(row.key.clone());
                t.anchor = Some(i);
            }
            t.cursor = Some(i);
            self.update_sel_info(t);
        }
        if resp.double_clicked() {
            self.acts.push(if row.is_dir { Act::Navigate(Loc::Dir(row.path.clone())) } else { Act::Open(row.path.clone()) });
        }
        if resp.middle_clicked() && row.is_dir {
            self.acts.push(Act::NavigateNewTab(Loc::Dir(row.path.clone())));
        }
        if resp.secondary_clicked() && !t.sel.contains(&row.key) {
            t.sel.clear();
            t.sel.insert(row.key.clone());
            t.cursor = Some(i);
            t.anchor = Some(i);
            self.update_sel_info(t);
        }
        // drag files onto folders, tabs, breadcrumbs or the sidebar
        if resp.drag_started() {
            if !t.sel.contains(&row.key) {
                t.sel.clear();
                t.sel.insert(row.key.clone());
                self.update_sel_info(t);
            }
            let folders = self.selected_kinds(t).into_iter().filter(|s| s.1).map(|s| s.0).collect();
            resp.dnd_set_drag_payload(DragFiles(self.selected_paths(t), false, folders));
        }
        // a folder takes what's dropped on it; a file, like the space around it, hands it to the folder it's in
        let dest = if row.is_dir { Some(row.path.as_path()) } else { row.path.parent() };
        if let Some(dest) = dest.map(Path::to_path_buf) {
            self.drop_zone(ui, resp, &dest);
        }
        // right-click: load the Windows menu for the selection, then show ours with it merged in
        if resp.secondary_clicked() {
            let paths = self.selected_paths(t);
            let base = paths.first().and_then(|p| p.parent()).map(|p| p.to_path_buf()).or_else(|| t.dir().map(|d| d.to_path_buf()));
            if let Some(base) = base {
                let extended = ui.input(|i| i.modifiers.shift);
                let m = self.menu_ctx(t, Some(row));
                self.ask_for_popup(m, false, (paths, base), extended, None);
            }
        }
    }

    /// A click on the name of the item already selected renames it, as in Explorer: once the time for a double-click
    /// has passed without a second click, and only while it's still the one selected.
    pub(super) fn rename_on_slow_click(&mut self, ctx: &egui::Context, t: &mut Tab) {
        let focused = ctx.input(|i| i.focused);
        if !focused {
            self.focused_since = None;
        } else if self.focused_since.is_none() {
            self.focused_since = Some(Instant::now());
        }
        let Some((key, at)) = &t.rename_click else { return };
        if t.sel.len() != 1 || !t.sel.contains(key) || t.rename.is_some() || !focused || t.band.is_some() {
            t.rename_click = None;
            return;
        }
        let wait = Duration::from_secs_f64(ctx.options(|o| o.input_options.max_double_click_delay));
        let pressed = ctx.input(|i| i.pointer.any_down());
        if at.elapsed() >= wait && !pressed {
            t.rename_click = None;
            self.acts.push(Act::StartRename);
        } else {
            ctx.request_repaint_after(wait.saturating_sub(at.elapsed()).max(Duration::from_millis(16)));
        }
    }

    /// Claim the empty list area. Call this BEFORE the rows are added: egui gives a
    /// click to the last widget registered under the pointer, so the rows win.
    fn background_claim(&self, ui: &mut Ui, t: &Tab) -> Response {
        let rect = ui.available_rect_before_wrap();
        ui.interact(rect, ui.scope_id().with(("bg", t.id)), Sense::click_and_drag())
    }

    /// A selection rectangle starts at `at`, a point on the screen. Without Ctrl it replaces the selection.
    fn start_band(&mut self, ui: &Ui, t: &mut Tab, at: egui::Pos2) {
        let kept = if ui.input(|i| i.modifiers.command) { t.sel.clone() } else { HashSet::new() };
        // in screen points until `band` knows where the list is scrolled to
        t.band = Some(Band { from: at, to: at, kept, on_screen: true });
        t.rename_click = None;
    }

    /// The selection rectangle, while it's dragged: what it touches is selected, more as it grows and less as it
    /// shrinks, and pulled past the list's top or bottom it scrolls the list. `hit` gives the items a rectangle in the
    /// list's own points touches.
    fn band<R>(&mut self, ui: &Ui, t: &mut Tab, bg: &Response, out: &egui::scroll_area::ScrollAreaOutput<R>, hit: impl Fn(Rect) -> Vec<usize>) {
        if bg.drag_started() && t.band.is_none() {
            if let Some(p) = ui.input(|i| i.pointer.press_origin()) {
                self.start_band(ui, t, p);
            }
        }
        let view = out.inner_rect;
        let offset = out.state.clamped_offset();
        let to_list = |p: egui::Pos2| (p - view.min + offset).to_pos2();
        let Some(band) = t.band.as_mut() else { return };
        if !ui.input(|i| i.pointer.primary_down()) {
            t.band = None;
            return;
        }
        if band.on_screen {
            band.from = to_list(band.from);
            band.on_screen = false;
        }
        let Some(pointer) = ui.input(|i| i.pointer.latest_pos()) else { return };
        band.to = to_list(pointer);
        let (from, to) = (band.from, band.to);
        let mut sel = band.kept.clone();
        let hits = hit(Rect::from_two_pos(from, to));
        let rows = self.rows(t, hits.first().copied().unwrap_or(0)..hits.last().map_or(0, |l| l + 1));
        let first = hits.first().copied().unwrap_or(0);
        for i in &hits {
            if let Some(row) = rows.get(i - first) {
                sel.insert(row.key.clone());
            }
        }
        if sel != t.sel {
            t.sel = sel;
            // the end the pointer is at, for Shift and the arrow keys to go on from
            let at_end = if to.y >= from.y { hits.last() } else { hits.first() };
            if let Some(&i) = at_end {
                t.cursor = Some(i);
                t.anchor = Some(i);
            }
            self.update_sel_info(t);
        }
        // pulled past the edge: the list follows, faster the further out
        let past = if pointer.y > view.bottom() { pointer.y - view.bottom() } else if pointer.y < view.top() { pointer.y - view.top() } else { 0.0 };
        if past != 0.0 {
            let y = (offset.y + past.clamp(-60.0, 60.0) * 0.5).clamp(0.0, (out.content_size.y - view.height()).max(0.0));
            ui.ctx().memory_mut(|m| m.data.insert_temp(band_scroll_id(t), y));
            ui.ctx().request_repaint();
        }
        let screen = |p: egui::Pos2| p - offset + view.min.to_vec2();
        let on_screen = Rect::from_two_pos(screen(from), screen(to));
        let painter = ui.painter().with_clip_rect(view);
        painter.rect_filled(on_screen, CornerRadius::same(by_look(0, 4)), if own() { DIM().gamma_multiply(0.14) } else { ACCENT().gamma_multiply(0.18) });
        painter.rect_stroke(on_screen, CornerRadius::same(by_look(0, 4)), Stroke::new(1.0_f32, ACCENT()), StrokeKind::Inside);
    }

    fn background_area(&mut self, ui: &mut Ui, t: &mut Tab, resp: Response) {
        // empty space: click clears the selection, right-click opens the folder menu
        if resp.clicked() && !ui.input(|i| i.modifiers.command || i.modifiers.shift) {
            t.sel.clear();
            self.update_sel_info(t);
        }
        let Some(dir) = t.dir().map(|d| d.to_path_buf()) else { return };
        if t.searching() {
            return;
        }
        self.drop_zone(ui, &resp, &dir);
        if resp.secondary_clicked() {
            t.sel.clear();
            self.update_sel_info(t);
            let extended = ui.input(|i| i.modifiers.shift);
            let m = self.menu_ctx(t, None);
            self.ask_for_popup(m, true, (Vec::new(), dir), extended, None);
        }
    }

    /// A place dragged files can be dropped into `dest`: true while they're over it, so it can light up.
    /// Letting go moves or copies them there.
    /// Files dragged over `resp` go into `dest` when let go. Some(whether they can) while they're over it.
    pub(super) fn drop_zone(&mut self, ui: &Ui, resp: &Response, dest: &Path) -> Option<DropLook> {
        let over = resp.dnd_hover_payload::<DragFiles>().is_some();
        // A folder row is handled before the empty space behind it, and takes the drop from it.
        if over && self.drop_hint.is_none() {
            self.drop_hint = Some(dest.to_path_buf());
        }
        // decided before letting go is taken: that takes the dragged files, and with them what there is to decide on
        let look = if over { self.drop_look(ui.ctx(), dest) } else { DropLook::No };
        // egui hands over whatever is being dragged to the first one asking, so only ask for files
        let files = egui::DragAndDrop::has_payload_of_type::<DragFiles>(ui.ctx());
        if let Some(drag) = if files { resp.dnd_release_payload::<DragFiles>() } else { None } {
            if look != DropLook::No {
                let elevate = look == DropLook::AsAdmin;
                self.acts.push(Act::Drop { srcs: drag.0.clone(), dest: dest.to_path_buf(), mode: DropMode::of(ui.input(|i| i.modifiers)), elevate, shelf: drag.1 });
            }
        }
        over.then_some(look)
    }

    /// What letting go of the dragged files on `dest` would do, or why it can't; None when no files are dragged.
    pub(super) fn drop_verdict(&mut self, ctx: &egui::Context, dest: &Path) -> Option<Result<Op, NoDrop>> {
        let drag = egui::DragAndDrop::payload::<DragFiles>(ctx)?;
        let op = match drop_plan(&drag.0, dest, DropMode::of(ctx.input(|i| i.modifiers))) {
            Ok((op, _)) => op,
            Err(e) => return Some(Err(e)),
        };
        if crate::archive::of(dest).is_some() {
            return Some(Err(NoDrop::Cant(fsx::NoWrite::ReadOnly)));
        }
        // what's known about its drive already, without asking a drive that may not answer
        if let Some(d) = self.drives.iter().find(|d| fsx::is_under(dest, &d.root)) {
            if self.drive_offline(d) {
                return Some(Err(NoDrop::Cant(fsx::NoWrite::Unreachable)));
            }
            if d.checked && !d.ready {
                return Some(Err(NoDrop::Cant(fsx::NoWrite::NotReady)));
            }
        }
        let check = self.drop_checks.entry(dest.to_path_buf()).or_insert_with(|| {
            let cell = Arc::new(std::sync::OnceLock::new());
            let (c, d, ctx) = (cell.clone(), dest.to_path_buf(), ctx.clone());
            // one at a time per server, so a dead one holds up nothing else
            bg::submit(dest, "drop-check", move || {
                let _ = c.set(fsx::can_add_to(&d));
                ctx.request_repaint();
            });
            cell
        });
        // until it's known, it looks possible: most places are
        Some(match check.get() {
            Some(Err(why)) => Err(NoDrop::Cant(*why)),
            _ => Ok(op),
        })
    }

    /// How a folder files are dragged over looks: they can go, they can with administrator rights, or they can't.
    /// Fine when nothing is dragged.
    pub(super) fn drop_look(&mut self, ctx: &egui::Context, dest: &Path) -> DropLook {
        match self.drop_verdict(ctx, dest) {
            None | Some(Ok(_)) => DropLook::Fine,
            // Windows asks for administrator rights itself when it's given the copy
            Some(Err(NoDrop::Cant(fsx::NoWrite::NoAccess))) if cfg!(windows) => DropLook::AsAdmin,
            Some(Err(_)) => DropLook::No,
        }
    }

    /// The label beside the pointer while files are dragged: what letting go would do, and where.
    pub(super) fn drag_overlay(&mut self, ctx: &egui::Context) {
        let hint = self.drop_hint.take();
        let pin = self.pin_hint.take();
        let shelf = std::mem::take(&mut self.shelf.over);
        let (Some(p), Some(pos)) = (egui::DragAndDrop::payload::<DragFiles>(ctx), ctx.pointer_interact_pos()) else {
            // the next drag asks again: rights and drives change
            self.drop_checks.clear();
            return;
        };
        let n = p.0.len();
        let (text, look) = match &hint {
            _ if pin.is_some() => (trf!("Pin to {section}", section = pin.unwrap_or_default()), DropLook::Fine),
            None if shelf => (trn!(n, "Put {n} item on the shelf", "Put {n} items on the shelf"), DropLook::Fine),
            None => (trn!(n, "{n} item", "{n} items"), DropLook::Fine),
            Some(dest) => {
                // a drive by its name, as everywhere else
                let drive = self.drives.iter().find(|d| fsx::same_path(&d.root, dest)).map(|d| d.title());
                let name = drive.unwrap_or_else(|| dest.file_name().map_or_else(|| dest.to_string_lossy().to_string(), |n| n.to_string_lossy().to_string()));
                let moving = matches!(drop_plan(&p.0, dest, DropMode::of(ctx.input(|i| i.modifiers))), Ok((Op::Move, _)));
                match (self.drop_look(ctx, dest), self.drop_verdict(ctx, dest)) {
                    (DropLook::AsAdmin, _) => (
                        if moving {
                            trn!(n, "Move {n} item to {name}: needs administrator rights, Windows will ask for them", "Move {n} items to {name}: needs administrator rights, Windows will ask for them", name = name)
                        } else {
                            trn!(n, "Copy {n} item to {name}: needs administrator rights, Windows will ask for them", "Copy {n} items to {name}: needs administrator rights, Windows will ask for them", name = name)
                        },
                        DropLook::AsAdmin,
                    ),
                    (_, Some(Err(why))) => (why_no_drop(why, &name), DropLook::No),
                    _ => (if moving { trn!(n, "Move {n} item to {name}", "Move {n} items to {name}", name = name) } else { trn!(n, "Copy {n} item to {name}", "Copy {n} items to {name}", name = name) }, DropLook::Fine),
                }
            }
        };
        let possible = look != DropLook::No;
        if !possible {
            ctx.set_cursor_icon(egui::CursorIcon::NoDrop);
        }
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("dragtip")));
        let mark = match look {
            DropLook::Fine => None,
            DropLook::AsAdmin => Some((I_LOCK, CAUTION())),
            DropLook::No => Some((I_CLOSE, WARN())),
        };
        let at = pos + vec2(14.0, 14.0);
        match mark {
            None => _ = tip_box(&painter, text, FontId::proportional(13.0), TEXT(), at, by_look(SEL_STRONG(), RAISED())),
            Some((icon, colour)) => {
                let r = tip_box(&painter, format!("{}  {text}", ic(icon)), icon_font(13.0), TEXT(), at, RAISED());
                painter.rect_stroke(r, CornerRadius::same(R_BUTTON()), Stroke::new(1.0_f32, colour), StrokeKind::Inside);
            }
        }
    }

    pub(super) fn toast_overlay(&mut self, ctx: &egui::Context) {
        let Some((msg, at, err)) = &self.toast else { return };
        if at.elapsed() > toast_time(msg) {
            self.toast = None;
            return;
        }
        // it rises a little while it comes
        let mut painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("toast")));
        let there = crate::motion::spring_from(ctx, egui::Id::unique(("toast", at)), 0.0, 1.0, crate::motion::MOVE, 0.004);
        painter.multiply_opacity(there);
        let from = painter.add(egui::Shape::Noop);
        toast_box(&painter, msg, *err, self.list_area);
        crate::motion::lower(ctx, painter.layer_id(), from, 8.0 * (1.0 - there), None);
        ctx.request_repaint_after(Duration::from_millis(200));
    }

    /// An update that's waiting for the person to choose to install it, such as one needing a package manager's password.
    pub(super) fn update_notice(&mut self, ctx: &egui::Context) {
        use crate::update::{Install, Status};
        let Some(updater) = &self.updater else { return };
        let Status::Available(version) = updater.status() else { return };
        if matches!(updater.install, Install::Machine { .. } | Install::Unmanaged) || self.update_notice_closed.as_deref() == Some(version.as_str()) {
            return;
        }
        let (mut install, mut later) = (false, false);
        egui::Area::new(egui::Id::unique("update_notice")).order(egui::Order::Foreground).anchor(Align2::RIGHT_BOTTOM, vec2(-16.0, -16.0)).show(ctx, |ui| {
            egui::Frame::new().fill(RAISED()).stroke(Stroke::new(1.0_f32, LINE())).corner_radius(R_CARD()).inner_margin(12).show(ui, |ui| {
                ui.label(trf!("Daleris {version} is available.", version = version));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    install = chrome::plain_button(ui, tr("Install")).clicked();
                    later = chrome::plain_button(ui, tr("Later")).clicked();
                });
            });
        });
        if install {
            updater.install_now();
        }
        if later {
            self.update_notice_closed = Some(version);
        }
    }

    // ------------------------------------------------------------------ preview

    /// Reads what the preview shows of the item it's for.
    fn read_preview(&mut self) {
        let (Some(p), Some(e)) = (self.preview.path.clone(), self.preview.entry.clone()) else { return };
        self.preview.reading = true;
        let (tx, generation, ctx, wanted) = (self.tx.clone(), self.preview.generation, self.ctx.clone(), self.preview_wanted.clone());
        bg::submit(&p.clone(), "preview", move || {
            // moved on while this was waiting its turn
            if wanted.load(Ordering::Relaxed) != generation {
                return;
            }
            // out of an archive, unless that takes long or the password, which only opening it asks for
            let copy = if !e.is_dir && fsx::is_remote(&p) {
                // every file someone clicks on, so only what comes in a moment
                if e.size > 8 << 20 { None } else { crate::remote::opened::peek(&p, 8 << 20).ok() }
            } else if !e.is_dir && crate::archive::is_inside(&p) { if e.size > 64 << 20 { None } else { crate::archive::to_temp(&p).ok() } } else { Some(p) };
            let content = copy.as_ref().map_or(PvContent::Binary, |p| load_preview(p, &e));
            let _ = tx.send(Msg::Preview { generation, content, copy });
            ctx.request_repaint();
        });
    }

    pub(super) fn preview_panel(&mut self, root: &mut Ui, t: &Tab, there: f32, stays: bool) {
        intro::spot(root.ctx(), "preview", root.available_rect_before_wrap().with_min_x(root.available_rect_before_wrap().right() - 200.0));
        // in every frame, and with a hundred thousand selected that's a long list of paths
        let target: Option<PathBuf> = if t.sel.len() == 1 { self.selected_paths(t).pop() } else { None };
        // from the list, which has it already; a look at the disk could stop the window on a dead server
        let listed = |p: &PathBuf| p.file_name().map(key_of).and_then(|n| t.entries.iter().find(|e| e.key() == n)).cloned();
        if target != self.preview.path {
            self.preview.generation += 1;
            self.preview.path = target.clone();
            self.preview.stamp = t.stamp;
            self.preview.reading = false;
            self.preview.entry = target.as_ref().and_then(listed).filter(|_| !t.searching());
            self.preview.content = PvContent::Nothing;
            self.preview.copy = None;
            self.preview_wanted.store(self.preview.generation, Ordering::Relaxed);
            if self.preview.entry.is_some() {
                self.preview.content = PvContent::Loading;
                self.read_preview();
            } else if let Some(p) = target.filter(|_| t.searching()) {
                let (generation, q) = (self.preview.generation, p.clone());
                self.away(&p, "preview", move || fsx::stat(&q), move |app, entry| {
                    if app.preview.generation == generation && entry.is_some() {
                        app.preview.entry = entry;
                        app.preview.content = PvContent::Loading;
                        app.read_preview();
                    }
                });
            }
        } else if self.preview.stamp != t.stamp && !self.preview.reading && !t.searching() {
            // the folder was read again: a file saved meanwhile is too. What's shown of it stays until that's done
            self.preview.stamp = t.stamp;
            let was = self.preview.entry.as_ref().map(|e| (e.size, e.mtime));
            if let Some(e) = target.as_ref().and_then(listed).filter(|e| was != Some((e.size, e.mtime))) {
                self.preview.generation += 1;
                self.preview_wanted.store(self.preview.generation, Ordering::Relaxed);
                self.preview.entry = Some(e);
                self.read_preview();
            }
        }
        // as wide as someone made it, and narrower for as long as the window has no room for that
        let most = (root.available_width() - LIST_LEAST).max(PREVIEW_LEAST);
        let id = root.scope_id().with("preview");
        let grip = id.with("__resize"); // i18n-ignore: egui's name for it
        if !root.ctx().read_response(grip).is_some_and(|r| r.dragged() || r.drag_stopped()) {
            self.preview_w = self.settings.preview_w.unwrap_or(by_look(300.0, 280.0)).min(most);
            let outer_rect = Rect::from_min_size(root.max_rect().min, vec2(self.preview_w, 1.0));
            root.ctx().data_mut(|d| d.insert_persisted(id, egui::containers::panel::PanelState { outer_rect }));
        }
        let made = |app: &mut App, ctx: &egui::Context, w: f32| {
            app.preview_w = w;
            if ctx.read_response(grip).is_some_and(|r| r.drag_stopped()) {
                app.settings.preview_w = Some(w);
                app.save_settings();
            }
        };
        if own() {
            // it slides in from the right, as wide as it stays, and takes with it what's below it
            let frame = shapes::side_sheet(egui::Margin::same(8)).outer_margin(egui::Margin { left: 4, right: 8, top: 8, bottom: 0 });
            let body = |app: &mut App, ui: &mut Ui| app.preview_body(ui, t);
            let id = egui::Id::unique("preview-body");
            if there >= 1.0 {
                let panel = egui::Panel::right("preview").default_size(self.preview_w).size_range(PREVIEW_LEAST..=most).frame(frame);
                let r = shapes::divided(root, panel, "preview", false, false, |ui| {
                    let room = ui.available_rect_before_wrap();
                    ui.scope_builder(egui::UiBuilder::new().scope_id(id).max_rect(room), |ui| body(self, ui));
                    ui.advance_cursor_after_rect(room);
                });
                made(self, root.ctx(), r.response.rect.width());
                return;
            }
            let w = self.preview_w;
            self.list_settles = if stays { there - 1.0 } else { there } * (w + shapes::GAP / 2.0);
            // its room first, and then the whole of it, of which only that much is in the window
            let room = egui::Panel::right("preview-moves").resizable(false).exact_size((w * there).max(1.0)).frame(egui::Frame::NONE).show_separator_line(false).show(root, |ui| ui.max_rect()).inner;
            let whole = Rect::from_min_size(room.min, vec2(w, room.height()));
            root.painter().add(frame.paint(whole - frame.total_margin()));
            let mut ui = root.new_child(egui::UiBuilder::new().scope_id(id).max_rect(whole - frame.total_margin()));
            ui.set_clip_rect(whole.intersect(root.clip_rect()));
            body(self, &mut ui);
            return;
        }
        let frame = egui::Frame::new().fill(SIDE()).inner_margin(egui::Margin::same(14));
        let r = egui::Panel::right("preview").resizable(true).default_size(self.preview_w).size_range(PREVIEW_LEAST..=most).frame(frame).show_separator_line(false).show(root, |ui| self.preview_body(ui, t));
        made(self, root.ctx(), r.response.rect.width());
    }

    fn preview_body(&mut self, ui: &mut Ui, t: &Tab) {
            let Some(e) = self.preview.entry.clone() else {
                self.preview_summary(ui, t, t.sel.len());
                return;
            };
            let path = self.preview.path.clone().unwrap();
            let high = ui.available_height();
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                let (w, top) = (ui.available_width(), ui.cursor().top());
                let mut main_end = top;
                if !matches!(self.preview.content, PvContent::Text { .. }) {
                    let shown = self.preview.copy.clone().unwrap_or_else(|| path.clone());
                    // a picture is as wide as the pane, and as high as leaves room for what's below it
                    let inset = by_look(12.0, 0.0);
                    let least = by_look(w.min(320.0) * 0.78, (w * 2.0 / 3.0).min(320.0));
                    let place = Rect::from_min_size(ui.cursor().min + vec2(inset, inset), vec2(w - 2.0 * inset, (high - self.preview.below - 12.0).max(least) - 2.0 * inset));
                    let ground = ui.painter().add(egui::Shape::Noop);
                    let h = match self.draw_large(ui, place, &shown, &e) {
                        Ok(r) => r.height() + 2.0 * inset,
                        Err(coming) => {
                            // icons are in the middle, and a picture that's still to come has the place of the one before
                            let h = self.preview.picture.filter(|_| coming).map_or(least, |s| super::fit_rect(place, s).height() + 2.0 * inset);
                            let r = Rect::from_min_size(ui.cursor().min, vec2(w, h));
                            if coming {
                                self.draw_icon(ui, Rect::from_center_size(r.center(), egui::Vec2::splat(w.min(h).min(320.0) * 0.5)), &shown, e.ext(), e.is_dir, e.attrs);
                            } else {
                                let r = if own() { r.shrink2(vec2(0.0, 24.0)) } else { Rect::from_center_size(r.center(), vec2(w.min(320.0), h)).shrink(12.0) };
                                self.draw_thumb(ui, r, &shown, e.ext(), e.is_dir, e.attrs, e.mtime);
                            }
                            h
                        }
                    };
                    if !own() {
                        let r = Rect::from_min_size(ui.cursor().min, vec2(w, h));
                        ui.painter().set(ground, egui::Shape::rect_filled(r, CornerRadius::same(R_CARD()), pal().code_bg));
                        glass::rim(ui.painter(), r, R_CARD());
                    }
                    ui.add_space(h + 12.0);
                    main_end = ui.cursor().top();
                }
                // words stand a little further in than pictures
                let pad = by_look(0, 12);
                egui::Frame::new().inner_margin(egui::Margin { left: pad, right: pad, top: by_look(0, 4), bottom: 0 }).show(ui, |ui| {
                let w = ui.available_width();
                ui.add(egui::Label::new(egui::RichText::new(&*e.name).size(16.0).strong()).wrap());
                ui.label(egui::RichText::new(self.type_name(e.ext(), e.is_dir)).color(DIM()));
                ui.add_space(8.0);
                match &self.preview.content {
                    PvContent::Text { text, truncated, lines } => {
                        egui::Frame::new().fill(pal().code_bg).corner_radius(by_look(6, 8)).inner_margin(10).show(ui, |ui| {
                            ui.set_width(w - 20.0);
                            let most = (high - (ui.cursor().top() - top) - self.preview.below - 12.0).max(200.0);
                            egui::ScrollArea::both().id_salt("pvtext").max_height(most).min_scrolled_height(most).auto_shrink([false, true]).show(ui, |ui| {
                                ui.add(egui::Label::new(egui::RichText::new(text).monospace().size(12.0).color(TEXT())).extend());
                            });
                        });
                        main_end = ui.cursor().top();
                        let note = if *truncated { trn!(*lines, "{n} line, preview truncated", "{n} lines, preview truncated") } else { trn!(*lines, "{n} line", "{n} lines") };
                        ui.label(egui::RichText::new(note).size(by_look(11.5, 12.0)).color(FAINT()));
                    }
                    PvContent::CloudOnly => {
                        let msg = format!("{}  {}", ic(I_CLOUD), tr("Online-only file. Open it, or choose \"Always keep on this device\", to download it."));
                        ui.add(egui::Label::new(egui::RichText::new(msg).font(icon_font(12.5)).color(CLOUD_BLUE())).wrap());
                    }
                    PvContent::Loading => {
                        ui.add(egui::Spinner::new().color(ACCENT()));
                    }
                    _ => {}
                }
                ui.add_space(10.0);
                let mut rows: Vec<(&str, String)> = Vec::new();
                if let PvContent::Folder { files, dirs, size } = &self.preview.content {
                    rows.push((tr("Contains"), format!("{}, {}", trn!(*files, "{n} file", "{n} files"), trn!(*dirs, "{n} folder", "{n} folders"))));
                    rows.push((tr("Files size"), fmt_size(*size)));
                } else if !e.is_dir {
                    rows.push((tr("Size"), trn!(e.size, "{size}  ({n} byte)", "{size}  ({n} bytes)", size = fmt_size(e.size))));
                }
                // an archive doesn't say when something was made, nor always when it was changed
                rows.extend([(tr("Modified"), e.mtime), (tr("Created"), e.ctime)].into_iter().filter(|(_, t)| *t > 0).map(|(l, t)| (l, fmt_filetime(t))));
                let attrs: Vec<&str> = [(fsx::A_READONLY, tx("Read-only")), (fsx::A_HIDDEN, tx("Hidden")), (fsx::A_SYSTEM, tx("System")), (fsx::A_COMPRESSED, tx("Compressed")), (fsx::A_ENCRYPTED, tx("Encrypted")), (fsx::A_REPARSE, tx("Link"))]
                    .iter()
                    .filter(|(b, _)| e.attrs & b != 0)
                    .map(|(_, n)| tr(*n))
                    .collect();
                if !attrs.is_empty() {
                    rows.push((tr("Attributes"), attrs.join(", ")));
                }
                let st = self.cloud_of(&path, e.attrs, t);
                if st != Cloud::None {
                    rows.push((tr("Status"), cloud_text(st).to_string()));
                }
                rows.push((tr("Location"), path.parent().map(fsx::readable).unwrap_or_default()));
                egui::Grid::new("pvinfo").num_columns(2).min_row_height(by_look(ui.spacing().interact_size.y, 24.0)).spacing(vec2(12.0, by_look(6.0, 4.0))).show(ui, |ui| {
                    for (k, v) in rows {
                        ui.label(egui::RichText::new(k).color(DIM()).size(12.5));
                        ui.add(egui::Label::new(egui::RichText::new(v).size(12.5)).wrap());
                        ui.end_row();
                    }
                });
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    let button = |ui: &mut Ui, label: &'static str| if own() { ui.add(chrome::Filled(egui::Button::new(label).min_size(vec2(0.0, 32.0)), CONTROL())) } else { ui.button(label) };
                    if button(ui, tr("Open")).clicked() {
                        self.acts.push(if e.is_dir { Act::Navigate(Loc::Dir(path.clone())) } else { Act::Open(path.clone()) });
                    }
                    if button(ui, tr("Properties")).clicked() {
                        self.acts.push(Act::Properties(path.clone()));
                    }
                });
                });
                let below = ui.cursor().top() - main_end;
                if (below - self.preview.below).abs() > 0.5 {
                    self.preview.below = below;
                    ui.ctx().request_repaint();
                }
            });
    }

    fn preview_summary(&mut self, ui: &mut Ui, t: &Tab, n_sel: usize) {
        ui.add_space(8.0);
        let (title, sub) = if n_sel > 1 {
            (trn!(n_sel, "{n} item selected", "{n} items selected"), if t.sel_info.1 > 0 { fmt_size(t.sel_info.1) } else { String::new() })
        } else if let Some(s) = &t.search {
            (trf!("Search: {text}", text = s.text), trn!(s.results.len(), "{n} result", "{n} results"))
        } else {
            match &t.loc {
                Loc::ThisPc => (tr("This PC").into(), trn!(self.drives.len(), "{n} drive", "{n} drives")),
                Loc::Settings | Loc::Downloads | Loc::Duplicates => (chrome::loc_title(&t.loc), String::new()),
                Loc::Dir(_) if t.error.is_some() || (t.loading && t.entries.is_empty()) => (t.loc.title(), String::new()),
                Loc::Dir(_) => (t.loc.title(), trn!(t.view.len(), "{n} item", "{n} items")),
            }
        };
        let r = Rect::from_min_size(ui.cursor().min + vec2((ui.available_width() - 96.0) / 2.0, 12.0), vec2(96.0, 96.0));
        // the words are at one height, whatever it is
        let shown = match &t.loc {
            Loc::Dir(d) if !t.searching() && (own() || n_sel <= 1) => {
                let d = d.clone();
                self.draw_thumb(ui, r, &d, "", true, fsx::A_READONLY, 0);
                true
            }
            _ if own() && t.searching() => {
                ui.painter().text(r.center(), Align2::CENTER_CENTER, ic(I_SEARCH), icon_font(44.0), OFF());
                true
            }
            Loc::ThisPc if own() => {
                self.draw_this_pc(ui, r.shrink(12.0));
                true
            }
            _ => false,
        };
        if shown {
            ui.add_space(120.0);
        }
        ui.vertical_centered(|ui| {
            ui.label(egui::RichText::new(title).size(16.0));
            ui.label(egui::RichText::new(sub).color(DIM()));
            ui.add_space(14.0);
            ui.label(egui::RichText::new(tr("Select a file to preview it.")).color(FAINT()));
        });
    }
}

/// How long a message stays: longer the more there is to read.
fn toast_time(msg: &str) -> Duration {
    Duration::from_secs(4 + (msg.chars().count() as u64 / 60).min(8))
}

/// A message at the bottom of the window. A long one takes more lines, upwards. Gives back where it is.
fn toast_box(painter: &egui::Painter, msg: &str, err: bool, list: Rect) -> Rect {
    let screen = painter.ctx().content_rect();
    // in Daleris's own look it's in the middle of the list, above the end of its sheet
    let (middle, end) = if own() && list.is_positive() { (list.center().x, list.bottom() - 12.0) } else { (screen.center().x, screen.bottom() - 44.0) };
    let g = wrapped(painter, msg.to_string(), FontId::proportional(13.5), TEXT(), (screen.width() - 48.0).min(560.0), 8);
    let size = g.size() + by_look(vec2(28.0, 16.0), vec2(40.0, 24.0));
    let r = Rect::from_min_size(pos2((middle - size.x / 2.0).clamp(screen.left() + 8.0, (screen.right() - 8.0 - size.x).max(8.0)), end - size.y), size);
    let corner = CornerRadius::same(by_look(8, 20));
    if own() {
        painter.add(painter.ctx().global_style().visuals.popup_shadow.as_shape(r, corner));
        painter.rect(r, corner, RAISED(), Stroke::new(1.0_f32, LINE()), StrokeKind::Inside);
    } else {
        painter.rect_filled(r, corner, RAISED());
    }
    if err {
        painter.rect_stroke(r, corner, Stroke::new(1.0_f32, WARN()), StrokeKind::Inside);
    }
    painter.galley(r.min + (size - g.size()) / 2.0, g, TEXT());
    r
}

/// More of the line something was found in, with what was looked for marked, and the folder the file is in.
fn found_tip(ui: &mut Ui, found: Option<&crate::inside::Found>, folder: Option<&str>) {
    if let Some(f) = found {
        let mut job = (*highlighted(ui, &f.line, &[f.marked().to_lowercase()], f32::INFINITY, 13.0).job).clone();
        job.wrap = egui::text::TextWrapping { max_width: 420.0, max_rows: 6, ..Default::default() };
        ui.label(job);
    }
    if let Some(folder) = folder {
        ui.label(egui::RichText::new(folder).size(12.0).color(DIM()));
    }
}

/// Where a selection rectangle pulled past the list's edge leaves the scrolling for the next frame.
/// How large a tile of the large icons is, its picture and two lines of name, at this zoom. The name keeps its size.
pub(super) fn tile_size(zoom: f32) -> (f32, f32) {
    if own() {
        // the picture and 8 around it, two lines of name, and 3 to the next
        return ((19.0 + 132.0 * zoom).round(), (65.0 + 96.0 * zoom).round());
    }
    ((28.0 + 88.0 * zoom).round(), (56.0 + 76.0 * zoom).round())
}

fn band_scroll_id(t: &Tab) -> egui::Id {
    egui::Id::unique(("band_scroll", t.id))
}

/// Why the dragged files can't go into the folder called `name`, beside the pointer.
pub(super) fn why_no_drop(why: NoDrop, name: &str) -> String {
    use fsx::NoWrite::*;
    match why {
        NoDrop::IntoItself => tr("A folder can't go inside itself").into(),
        NoDrop::AlreadyThere => trf!("Already in {name}", name = name),
        NoDrop::Cant(NoAccess) => trf!("You don't have permission to add to {name}", name = name),
        NoDrop::Cant(ReadOnly) => trf!("{name} is read-only", name = name),
        NoDrop::Cant(NotReady) => trf!("{name} isn't ready: no disk in the drive, or it's locked", name = name),
        NoDrop::Cant(Unreachable) => trf!("{name} can't be reached right now", name = name),
        NoDrop::Cant(SignIn) => trf!("{name} needs you to sign in again", name = name),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum DropLook {
    Fine,
    /// only with administrator rights, which Windows asks for
    AsAdmin,
    No,
}

/// The outline of a place files are dragged over: the accent where they can go, orange where Windows will ask for
/// administrator rights, the warning colour where they can't.
pub(super) fn drop_mark(p: &egui::Painter, r: Rect, radius: u8, look: DropLook) {
    if look == DropLook::Fine {
        p.rect_stroke(r, CornerRadius::same(radius), Stroke::new(by_look(1.0_f32, 2.0), ACCENT()), StrokeKind::Inside);
    } else if look == DropLook::AsAdmin {
        if !own() {
            p.rect_filled(r, CornerRadius::same(radius), CAUTION().gamma_multiply(0.12));
        }
        p.rect_stroke(r, CornerRadius::same(radius), Stroke::new(1.5_f32, CAUTION()), StrokeKind::Inside);
    } else {
        if !own() {
            p.rect_filled(r, CornerRadius::same(radius), WARN().gamma_multiply(0.12));
        }
        p.rect_stroke(r, CornerRadius::same(radius), Stroke::new(1.5_f32, WARN()), StrokeKind::Inside);
    }
}

/// The drive letter a path starts with, as in Z:\Projects. None for \server\share paths and on Linux and macOS.
fn drive_letter_of(p: &Path) -> Option<char> {
    let s = p.to_string_lossy();
    let mut chars = s.chars();
    let (letter, colon) = (chars.next()?, chars.next()?);
    (cfg!(windows) && letter.is_ascii_alphabetic() && colon == ':').then(|| letter.to_ascii_uppercase())
}

#[cfg(test)]
mod toast_tests {
    use super::*;

    #[test]
    fn a_long_message_stays_in_the_window_and_up_longer() {
        let ctx = egui::Context::default();
        let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(700.0, 500.0));
        let long = format!("Rename failed: {}", "/a-folder-with-a-long-name".repeat(40));
        let (mut boxes, mut tip) = (Vec::new(), Rect::NOTHING);
        let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| {
            boxes = ["Copied", "Rename failed: it's in use", &long].map(|m| toast_box(ui.painter(), m, true, Rect::NOTHING)).to_vec();
            // beside the pointer in the window's last corner
            tip = tip_box(ui.painter(), long.clone(), FontId::proportional(13.0), TEXT(), pos2(690.0, 490.0), RAISED());
        });
        out.textures_delta.clear();
        assert!(boxes.iter().chain([&tip]).all(|r| screen.contains_rect(*r)), "{boxes:?} {tip:?}");
        assert!(boxes[2].height() > 3.0 * boxes[0].height() && boxes.iter().all(|r| r.bottom() == boxes[0].bottom()));
        assert!(toast_time("Copied") == Duration::from_secs(4) && toast_time(&long) == Duration::from_secs(12));
    }
}

#[cfg(all(test, windows))]
mod letter_tests {
    use super::*;

    #[test]
    fn a_disconnected_drive_is_named_by_its_own_letter() {
        assert_eq!(drive_letter_of(Path::new(r"z:\Projects")), Some('Z'));
        assert_eq!(drive_letter_of(Path::new(r"\fileserver\projects")), None);
        assert_eq!(drive_letter_of(Path::new("")), None);
    }
}
