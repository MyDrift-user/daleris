//! Everything the UI asks for is queued as an `Act` and carried out here,
//! after the frame is drawn (so no UI borrow is held while dialogs run).

use super::*;
use crate::newitems::{How, Template};

/// How many closed tabs a window remembers.
const CLOSED_KEPT: usize = 25;

/// What a field for a name says an item is to be called now, without spaces around it. None when nobody changed it: a name
/// that has such spaces already keeps them.
pub(super) fn new_name(typed: &str, old: &str) -> Option<String> {
    let new = typed.trim();
    (typed != old && !new.is_empty() && new != old).then(|| new.to_string())
}

impl App {
    pub(super) fn apply(&mut self, a: Act) {
        let ai = self.active;
        let mut t = std::mem::replace(&mut self.tabs[ai], Tab::new(0, Loc::ThisPc));
        if self.not_in_archives(&a, &t) || self.not_on_servers(&a, &t) {
            self.tabs[ai] = t;
            return;
        }
        if self.opens_found(&a, &t) {
            self.remember_search(&t);
        }
        match a {
            Act::Navigate(loc) => self.navigate(&mut t, loc),
            Act::OpenSearch(id, false) => self.open_search(&mut t, &id),
            Act::OpenSearch(id, true) => {
                self.tabs[ai] = t;
                self.open_search_apart(&id);
                return;
            }
            Act::ChangeSearch(id) => self.change_search(&mut t, &id),
            Act::OpenAt(dir, name) => {
                self.tabs[ai] = t;
                self.open_tab(Loc::Dir(dir), true);
                if let Some(t) = self.tabs.get_mut(self.active) {
                    t.select_after_load = name;
                }
                return;
            }
            Act::NavigateNewTab(loc) => {
                self.tabs[ai] = t;
                self.open_tab(loc, true);
                return;
            }
            Act::Open(p) => {
                if !self.picker_takes_open(std::slice::from_ref(&p), &mut t) {
                    self.open_file(&mut t, p);
                }
            }
            Act::OpenWith(p) if fsx::is_remote(&p) => self.with_file_from(p, |_, p| shell::open_with(&p)),
            Act::OpenWith(p) if crate::archive::is_inside(&p) => self.with_copy_of(p, |_, p| shell::open_with(&p)),
            Act::OpenWith(p) => shell::open_with(&p),
            Act::RunAdmin(p) => shell::run_as_admin(&p),
            Act::Sandbox(paths) => self.open_in_sandbox(paths),
            Act::Extract(file) => self.extract_archive(file, None),
            Act::ExtractTo(paths) => self.pick_folder(move |app, to| match paths.as_slice() {
                [one] if !crate::archive::is_inside(one) => app.extract_archive(one.clone(), Some(to)),
                _ => app.run_op(Op::Copy, paths, Some(to)),
            }),
            Act::Pack(paths, ending) => self.pack(paths, ending),
            Act::PackAs(paths) => self.ask_pack(paths),
            Act::TwoPanes | Act::NextPane => {
                self.tabs[ai] = t;
                if matches!(a, Act::NextPane) {
                    self.next_pane();
                } else {
                    self.set_panes(self.panes.is_none(), None);
                    self.keep_panes_setting();
                }
                return;
            }
            Act::Across(moving) => {
                let paths = self.selected_paths(&t);
                if let (Some(to), false) = (self.across(), paths.is_empty()) {
                    self.paste_files(paths, moving, to);
                }
            }
            Act::Unseal => {
                if let Some((file, _)) = t.dir().and_then(crate::archive::of) {
                    let wrong = crate::archive::password(&file).is_some();
                    self.ask_password(file, wrong, |app| app.acts.push(Act::Retry));
                }
            }
            Act::OpenLocation(p) => {
                if let Some(parent) = p.parent() {
                    let name = p.file_name().map(|n| key_of(n).into_owned());
                    self.navigate(&mut t, Loc::Dir(parent.to_path_buf()));
                    t.select_after_load = name;
                }
            }
            Act::Back => {
                if let Some(l) = t.back.pop() {
                    let cur = std::mem::replace(&mut t.loc, l);
                    t.fwd.push(cur);
                    self.start_load(&mut t, false);
                }
            }
            Act::Forward => {
                if let Some(l) = t.fwd.pop() {
                    let cur = std::mem::replace(&mut t.loc, l);
                    t.back.push(cur);
                    self.start_load(&mut t, false);
                }
            }
            Act::Up => {
                if let Loc::Dir(p) = &t.loc {
                    let up = match fsx::parent_of(p) {
                        Some(par) => Loc::Dir(par),
                        None => Loc::ThisPc,
                    };
                    self.navigate(&mut t, up);
                }
            }
            Act::Refresh => {
                if let Some(s) = &t.search {
                    let roots = s.index.roots.clone();
                    self.forget_indexes(|i| search::roots_equal(&i.roots, &roots));
                    self.query_changed(&mut t);
                } else if t.loc == Loc::Duplicates {
                    self.look_for_duplicates();
                } else {
                    self.refresh_clouds();
                    if let Some(d) = t.dir() {
                        self.sizer.invalidate_under(d); // recount folder sizes too
                    }
                    self.start_load(&mut t, true);
                }
            }
            Act::NewTab { .. } if self.settings.no_tabs => {}
            Act::NewTab { same } => {
                let loc = if same && !t.loc.is_page() { t.loc.clone() } else { self.new_tab_loc(&t.loc) };
                self.tabs[ai] = t;
                self.open_tab(loc, true);
                return;
            }
            Act::CloseTab(i) => {
                self.tabs[ai] = t;
                if i >= self.tabs.len() {
                    // a second close in the same frame, from when the list was longer
                } else if self.tabs.len() > 1 {
                    let gone = self.tabs.remove(i);
                    self.search_closed(&gone);
                    if self.closed.len() == CLOSED_KEPT {
                        self.closed.remove(0);
                    }
                    self.closed.push(ClosedTab { at: i, loc: gone.loc, back: gone.back, fwd: gone.fwd });
                    let_go(gone.entries);
                    self.drop_thumbs();
                    if self.active > i || self.active >= self.tabs.len() {
                        self.active = self.active.saturating_sub(1);
                    }
                } else {
                    self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                return;
            }
            Act::ReopenTab => {
                self.tabs[ai] = t;
                if self.settings.no_tabs {
                    return;
                }
                let Some(c) = self.closed.pop() else { return };
                // a page there's a tab of already is only shown
                if c.loc.is_page() && self.tabs.iter().any(|x| x.loc == c.loc) {
                    self.show_page(c.loc);
                    return;
                }
                self.open_tab(c.loc, true);
                let mut tab = self.tabs.pop().expect("just opened");
                (tab.back, tab.fwd) = (c.back, c.fwd);
                let at = c.at.min(self.tabs.len());
                self.tabs.insert(at, tab);
                self.active = at;
                return;
            }
            Act::MoveTab(from, to) => {
                self.tabs[ai] = t;
                if from < self.tabs.len() && to < self.tabs.len() {
                    let tab = self.tabs.remove(from);
                    self.tabs.insert(to, tab);
                    // the tab in front stays in front, wherever it is now
                    self.active = if self.active == from {
                        to
                    } else if from < self.active && to >= self.active {
                        self.active - 1
                    } else if from > self.active && to <= self.active {
                        self.active + 1
                    } else {
                        self.active
                    };
                }
                return;
            }
            Act::TabsToWindows => {
                self.tabs[ai] = t;
                self.tabs_to_windows();
                return;
            }
            Act::TabOut(i) => {
                self.tabs[ai] = t;
                if let Some(loc) = self.tabs.get(i).map(|t| t.loc.clone()) {
                    self.tab_out(i, loc);
                }
                return;
            }
            Act::SwitchTab(i) => {
                self.tabs[ai] = t;
                if i < self.tabs.len() {
                    self.active = i;
                    self.tabs[i].dirty = true;
                    self.drop_thumbs();
                }
                return;
            }
            Act::Copy | Act::Cut => {
                let paths = self.selected_paths(&t);
                self.to_clipboard(&paths, matches!(a, Act::Cut));
            }
            Act::Paste => {
                if let (Some(dir), false) = (t.dir().map(|d| d.to_path_buf()), t.searching()) {
                    self.paste(dir);
                }
            }
            Act::CopyPath => {
                let paths = self.selected_paths(&t);
                let text = paths.iter().map(|p| if fsx::is_remote(p) { fsx::readable(p) } else { format!("\"{}\"", p.display()) }).collect::<Vec<_>>().join("\r\n");
                shell::clipboard_set_text(&text);
                self.toast(tr("Path copied"), false);
            }
            Act::StartRename => {
                let paths = self.selected_paths(&t);
                if let [p] = paths.as_slice() {
                    let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    let key = key_of(if t.searching() { p.as_os_str() } else { p.file_name().unwrap_or_default() }).into_owned();
                    t.rename = Some(Rename { key, path: p.clone(), buf: name, focus: true });
                } else if !paths.is_empty() && !paths.iter().any(|p| fsx::is_shell(p) || fsx::is_remote(p)) {
                    self.ask_rename_many(&t, paths);
                }
            }
            Act::CommitRename => {
                if let Some(r) = t.rename.take() {
                    self.commit_rename(&mut t, r);
                }
            }
            Act::Delete(permanent) => {
                let paths = self.selected_paths(&t);
                if !paths.is_empty() {
                    if permanent {
                        self.ask_delete(paths);
                    } else {
                        self.run_op(Op::Recycle, paths, None);
                    }
                }
            }
            Act::NewFolder | Act::NewTextFile | Act::NewFrom(_) => {
                if let Some(dir) = t.dir().map(|d| d.to_path_buf()) {
                    let what = match a {
                        Act::NewFolder => None,
                        Act::NewFrom(what) => Some(what),
                        _ => Some(text_document()),
                    };
                    self.create_new(&mut t, &dir, what);
                }
            }
            Act::NewLikeWindows(key) => {
                if let Some(dir) = t.dir().map(|d| d.to_path_buf()) {
                    let what = match key.as_str() {
                        "v:newfolder" => Some(None),
                        "v:.txt" => Some(Some(text_document())),
                        "v:newlink" => crate::newitems::for_ending(".lnk").map(Some),
                        k => k.strip_prefix("v:.").and_then(|e| crate::newitems::for_ending(&format!(".{e}"))).map(Some),
                    };
                    match what {
                        Some(what) => self.create_new(&mut t, &dir, what),
                        // one of an app from the store, which only Windows knows how to make
                        None => self.new_by_windows(&mut t, dir, key),
                    }
                }
            }
            Act::NativeProperties(p) => shell::properties(&p),
            Act::CustomizeMenu => {
                // edit exactly the menu that was just open
                if self.customizer.target.is_some() {
                    self.customizer.sample = 5;
                }
                self.customizer.built_for = None;
                self.tabs[ai] = t;
                self.apply(Act::OpenSettings(Some(settings_page::Page::ContextMenu)));
                return;
            }
            Act::Properties(p) => {
                if self.settings.native_props && !fsx::is_remote(&p) {
                    shell::properties(&p);
                } else {
                    // the whole selection when the clicked item is part of it
                    let sel = self.selected_paths(&t);
                    let paths = if sel.iter().any(|s| fsx::same_path(s, &p)) { sel } else { vec![p] };
                    self.open_props(paths);
                }
            }
            Act::NativeMenu(items) => {
                if let Some(dir) = t.dir().map(|d| d.to_path_buf()) {
                    let paths = if items { self.selected_paths(&t) } else { Vec::new() };
                    let base = if items { paths.first().and_then(|p| p.parent()).map(|p| p.to_path_buf()).unwrap_or(dir) } else { dir };
                    let items = paths.clone();
                    let at = self.classic_at.take().map(|p| p * self.ctx.pixels_per_point()).map(|p| (p.x.round() as i32, p.y.round() as i32));
                    self.aside("windows-menu", move || shell::native_menu(&items, &base, at), move |app, chosen| app.acts.extend(own_act(chosen, &paths)));
                }
            }
            Act::PinTo(..) | Act::NewSectionWith(_) | Act::Unpin(_) if policy::current().sidebar_locked() => {}
            Act::PinTo(sec, p) => {
                let title = self.settings.sections.iter().find(|s| s.id == sec).map(|s| s.title.clone()).unwrap_or_default();
                self.pin_to(&sec, p);
                self.toast(trf!("Pinned to {section}", section = tr_dyn(&title)), false);
            }
            Act::NewSectionWith(p) => {
                self.new_section(Some(p));
            }
            Act::Unpin(p) => {
                for s in &mut self.settings.sections {
                    s.pins.retain(|x| !fsx::same_path(x, &p));
                }
            }
            Act::OpenMany(paths) => {
                if !self.picker_takes_open(&paths, &mut t) {
                    paths.into_iter().for_each(|p| self.open_file(&mut t, p));
                }
            }
            Act::TerminalAt(d) => shell::open_terminal(&d),
            Act::PasteInto(dest) => self.paste(dest),
            Act::SetView(_) if policy::is_fixed("view") => {}
            Act::TogglePreview if policy::is_fixed("preview") => {}
            Act::ToggleHidden if policy::is_fixed("hidden") => {}
            Act::SetView(v) => self.settings.view = v,
            Act::TogglePreview => self.settings.show_preview = !self.settings.show_preview,
            Act::ToggleHidden => {
                self.settings.show_hidden = !self.settings.show_hidden;
                t.dirty = true;
                self.tabs.iter_mut().for_each(|o| o.dirty = true);
            }
            Act::OpenSettings(page) => {
                if let Some(p) = page {
                    self.settings_page = p;
                }
                if t.loc != Loc::Settings {
                    self.tabs[ai] = t;
                    self.show_page(Loc::Settings);
                    return;
                }
            }
            Act::Downloads => {
                self.tabs[ai] = t;
                self.show_page(Loc::Downloads);
                return;
            }
            Act::Duplicates(folders) => {
                self.tabs[ai] = t;
                self.show_page(Loc::Duplicates);
                self.find_duplicates(folders);
                return;
            }
            Act::KeepLocal(keep) => {
                let fails = self.selected_paths(&t).iter().filter(|p| fsx::set_pin(p, keep).is_err()).count();
                if fails > 0 {
                    self.toast(trn!(fails, "{n} item couldn't be changed", "{n} items couldn't be changed"), true);
                } else if keep {
                    self.toast(tr("Downloading. These will always be kept on this device"), false);
                } else {
                    self.toast(tr("Freeing up space. The files stay available online"), false);
                }
                self.start_load(&mut t, true);
            }
            Act::Terminal => {
                if let Some(d) = t.dir() {
                    shell::open_terminal(d);
                }
            }
            Act::AddPlace => self.add_place(None),
            Act::PlaceAgain => self.place_again(),
            Act::AskServer => {
                // nothing known to ask about: another try finds out
                if !t.dir().map(Path::to_path_buf).is_some_and(|d| self.ask_server(&d)) {
                    self.start_load(&mut t, false);
                }
            }
            Act::ConnectServer(url, user, pass) => {
                #[cfg(not(windows))]
                {
                    let tx = self.tx.clone();
                    let ctx = self.ctx.clone();
                    self.toast(trf!("Connecting to {url}…", url = url), false);
                    shell::connect_server(url, user, pass, move |r| {
                        let _ = tx.send(Msg::Connected(r));
                        ctx.request_repaint();
                    });
                }
                #[cfg(windows)]
                let _ = (url, user, pass);
            }
            Act::Disconnect(l) => {
                if let Some(root) = self.drives.iter().find(|d| d.letter == l).map(|d| d.root.clone()) {
                    #[cfg(windows)]
                    let job = move || shell::disconnect_drive(l);
                    #[cfg(not(windows))]
                    let job = { let root = root.clone(); move || shell::unmount(&root) };
                    self.away(&root, "disconnect", job, |app, r| {
                        if let Err(e) = r {
                            app.toast(e, true);
                        }
                        app.refresh_drives();
                    });
                }
            }
            Act::Eject(l) => {
                if let Some(d) = self.drives.iter().find(|d| d.letter == l).cloned().filter(|_| !self.ejecting.contains(&l)) {
                    self.ejecting.push(l);
                    // watching a folder on it would keep it from going
                    for o in self.tabs.iter_mut().chain([&mut t]).filter(|o| o.dir().is_some_and(|p| fsx::is_under(p, &d.root))) {
                        o.watcher = None;
                        o.watched = None;
                    }
                    let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
                    bg::spawn("eject", move || {
                        let result = crate::eject::eject(&d);
                        let _ = tx.send(Msg::Ejected { drive: d, result });
                        ctx.request_repaint();
                    });
                }
            }
            Act::Undo => self.undo(),
            Act::SelectAll => {
                let n = self.row_count(&t);
                t.sel = self.rows(&t, 0..n).into_iter().map(|r| r.key).collect();
                self.update_sel_info(&mut t);
            }
            Act::Shelf(what) => self.shelf_act(&t, what),
            Act::Git(what) => self.git_act(what),
            Act::Drop { srcs, dest, mode, elevate, shelf } => {
                if let Ok((op, srcs)) = drop_plan(&srcs, &dest, mode) {
                    if elevate {
                        // Windows's own copy asks for administrator rights, as when dropping there in Explorer
                        let tx = self.tx.clone();
                        let srcs = if op == Op::Move { ops::without_inner(srcs) } else { srcs };
                        let leaving = if shelf && op == Op::Move { srcs.clone() } else { Vec::new() };
                        let touched = [srcs.clone(), vec![dest.clone()]].concat();
                        shell::file_op(op, srcs, Some(dest), move |r| {
                            if !leaving.is_empty() {
                                shelf::left(&leaving);
                            }
                            let _ = tx.send(Msg::Then(Box::new(move |app| app.search_follows(touched, Vec::new()))));
                            let _ = tx.send(Msg::OpDone(r));
                        });
                    } else if shelf {
                        self.shelf_job(op, srcs, dest);
                    } else {
                        self.run_op(op, srcs, Some(dest));
                    }
                }
            }
            Act::Import(files) => {
                if let Some(dir) = t.dir().map(|d| d.to_path_buf()) {
                    self.run_op(Op::Copy, files, Some(dir));
                }
            }
            Act::ShellInvoke(id) => {
                match &self.shell_menu {
                    Some(sm) if menu_memory::new_menu(&sm.entries).iter().any(|e| e.id == id) => {
                        let key = menu_memory::find(&sm.entries, &|e| e.id == id).map(|e| e.key.clone()).unwrap_or_default();
                        self.acts.push(Act::NewLikeWindows(key));
                    }
                    Some(sm) if sm.is_live() => self.shell_invoke(sm, id),
                    // chosen before Windows had its menu ready: done as soon as it is
                    Some(sm) => self.shell_waits = menu_memory::find(&sm.entries, &|e| e.id == id).map(|e| (self.popup_serial, e.key.clone())),
                    None => {}
                }
            }
            Act::CopyContents(p) if crate::archive::is_inside(&p) => self.with_copy_of(p, |app, p| app.acts.push(Act::CopyContents(p))),
            Act::CopyContents(p) => {
                let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
                bg::submit(&p.clone(), "read", move || {
                    let p = if fsx::is_remote(&p) { crate::remote::opened::peek(&p, 64 << 20) } else { Ok(p) };
                    let mut b = Vec::new();
                    let read = p.and_then(|p| std::io::Read::read_to_end(&mut crate::util::open_plain(&p)?, &mut b));
                    let text = read.map(|_| String::from_utf8_lossy(&b).into_owned()).map_err(|e| e.to_string());
                    let _ = tx.send(Msg::FileText(text));
                    ctx.request_repaint();
                });
            }
            Act::OpenTarget(lnk) => {
                let id = t.id;
                self.away(&lnk.clone(), "shortcut", move || shell::shortcut_target(&lnk), move |app, target| match target {
                    Some(target) => app.with_tab(id, |app, t| {
                        if let Some(parent) = target.parent() {
                            app.navigate(t, Loc::Dir(parent.to_path_buf()));
                            t.select_after_load = target.file_name().map(|n| n.to_string_lossy().to_string());
                        }
                    }),
                    None => app.toast(tr("This shortcut doesn't point to a file or folder"), true),
                });
            }
            Act::NewWindow(p) => {
                self.new_window_with(&Loc::Dir(p), None, None);
            }
            Act::RunCustom(i) => {
                if let (Some(c), Some(dir)) = (self.settings.commands().get(i).cloned(), t.dir().map(|d| d.to_path_buf())) {
                    let paths = self.selected_paths(&t);
                    // from the ribbon bar it's for the folder that's open
                    let dir = paths.first().filter(|_| !c.on_bar()).and_then(|p| p.parent()).map(|p| p.to_path_buf()).unwrap_or(dir);
                    if let Err(e) = menu::run_custom(&c, &paths, &dir) {
                        self.toast(e, true);
                    }
                }
            }
            Act::Sort(k, asc) => {
                let mut s = t.spec();
                if let Some(a) = asc {
                    s.asc = a;
                } else if s.key != k {
                    s.key = k;
                    s.asc = k.starts_ascending();
                }
                self.set_sort(&mut t, s);
            }
            Act::FoldersFirst(on) => {
                let mut s = t.spec();
                s.dirs_first = on;
                if let Some(d) = t.dir().filter(|_| !t.searching()) {
                    self.settings.folder_firsts.insert(folder_key(d), on);
                }
                self.set_sort(&mut t, s);
            }
            Act::ResetSort => self.reset_sort(&mut t),
            Act::ToggleDotfiles if policy::is_fixed("hide_dots") => {}
            Act::ToggleDotfiles => {
                self.settings.hide_dotfiles = !self.settings.hide_dotfiles;
                t.dirty = true;
                self.tabs.iter_mut().for_each(|o| o.dirty = true);
                if t.searching() {
                    self.query_changed(&mut t);
                }
                self.save_settings();
            }
            Act::CancelLoad => {
                t.cancel.store(true, Ordering::Relaxed);
                t.generation += 1;
                t.loading = false;
                t.refreshing = false;
                t.retry_at = None;
                // what's already there can stay, if this was only a refresh
                if t.entries.is_empty() {
                    t.error = Some(FolderError::new(FailKind::Cancelled, ""));
                }
            }
            Act::Retry => {
                if let Some((site, _)) = t.dir().filter(|d| fsx::is_remote(d)).and_then(crate::remote::of) {
                    crate::remote::again(&site);
                }
                t.retry_wait = FIRST_RETRY;
                // a saved search waits for its folder, as after signing in, and a load from the start would empty the box
                let waits = t.saved.is_some();
                self.start_load(&mut t, waits);
            }
            Act::CredentialManager => shell::credential_manager(),
            Act::Unlock(root) => {
                fsx::unlock_bitlocker(&root);
                // it opens by itself once unlocked; look sooner than usual
                t.retry_at = Some(Instant::now() + Duration::from_secs(2));
            }
            Act::Reconnect => {
                if let Some(p) = t.dir().map(Path::to_path_buf) {
                    t.reconnecting = true;
                    t.retry_at = None;
                    let (tx, ctx, tab) = (self.tx.clone(), self.ctx.clone(), t.id);
                    let owner = self.owner_window();
                    bg::spawn("reconnect", move || {
                        let result = fsx::reconnect_for(&p, owner, true);
                        let _ = tx.send(Msg::Reconnected { tab, result });
                        ctx.request_repaint();
                    });
                }
            }
            Act::ClearFilter => {
                t.filter = ListFilter::default();
                t.filter_ext.clear();
                t.dirty = true;
                if t.searching() {
                    self.query_changed(&mut t);
                }
            }
        }
        self.tabs[ai] = t;
        if self.started.elapsed() > Duration::from_secs(1) {
            self.save_settings();
        }
    }

    /// To the tab with one of Daleris's own pages, a new one if there's none yet.
    fn show_page(&mut self, page: Loc) {
        match self.tabs.iter().position(|x| x.loc == page) {
            Some(i) => self.active = i,
            None => self.open_tab(page, true),
        }
    }

    pub(super) fn to_clipboard(&mut self, paths: &[PathBuf], cut: bool) {
        if paths.is_empty() || !shell::clipboard_set_files(paths, cut) {
            return;
        }
        let n = paths.len();
        let text = if paths.iter().any(|p| fsx::is_remote(p)) {
            if cut { trn!(n, "Cut {n} item. Paste in Daleris", "Cut {n} items. Paste in Daleris") } else { trn!(n, "Copied {n} item. Paste in Daleris", "Copied {n} items. Paste in Daleris") }
        } else if cut {
            trn!(n, "Cut {n} item. Paste here or in any app", "Cut {n} items. Paste here or in any app")
        } else {
            trn!(n, "Copied {n} item. Paste here or in any app", "Copied {n} items. Paste here or in any app")
        };
        self.toast(text, false);
    }

    /// What's on the clipboard, into `dest`: files on a disk or a device by Daleris itself, anything else another app
    /// copied by Windows, as Explorer pastes it.
    fn paste(&mut self, dest: PathBuf) {
        if let Some((files, cut)) = shell::clipboard_get_files().filter(|(f, _)| !f.is_empty()) {
            self.paste_files(files, cut, dest);
            return;
        }
        #[cfg(windows)]
        if shell::clipboard_has_virtual_files() || crate::shellns::clipboard_has_items() {
            if fsx::is_remote(&dest) {
                self.toast(tr("What's on the clipboard has to be pasted on this PC first"), true);
                return;
            }
            let tx = self.tx.clone();
            let ctx = self.ctx.clone();
            shell::paste_through_shell(&dest, self.hwnd, move |r| {
                let _ = tx.send(Msg::OpDone(r.map_err(|e| trf!("Paste failed: {error}", error = e))));
                ctx.request_repaint();
            });
            return;
        }
        #[cfg(windows)]
        log::info!("nothing to paste: the clipboard holds {:?}", shell::clipboard_formats());
    }

    /// A folder can't go into itself: copying it there would keep copying the copy until paths get too long.
    fn paste_files(&mut self, files: Vec<PathBuf>, cut: bool, dest: PathBuf) {
        if files.iter().any(|f| fsx::same_path(f, &dest) || fsx::is_under(&dest, f)) {
            self.toast(tr("A folder can't be pasted into itself"), true);
            return;
        }
        self.run_op(if cut { Op::Move } else { Op::Copy }, files, Some(dest));
    }

    /// Copies, moves and deletes run in Daleris's own window. The Recycle Bin takes no time that would need one.
    pub(super) fn run_op(&mut self, op: Op, files: Vec<PathBuf>, dest: Option<PathBuf>) {
        let kind = match op {
            Op::Copy => crate::fileops::Kind::Copy,
            Op::Move => crate::fileops::Kind::Move,
            Op::Recycle => return self.recycle(files, None),
        };
        self.start_job(kind, files, dest);
    }

    /// To the Recycle Bin or Trash. With `copies`, only those of `files` go that can while a copy of each stays.
    pub(super) fn recycle(&mut self, files: Vec<PathBuf>, copies: Option<crate::duplicates::Plan>) {
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        let files = super::ops::without_inner(files);
        let label = match files.as_slice() {
            [one] => trf!("Deleting \"{name}\"", name = ops::file_name(one)),
            more => trf!("Deleting {count} items", count = if copies.is_some() { copies.iter().flatten().map(|g| g.1.len()).sum() } else { more.len() }),
        };
        let busy = self.activity.begins(I_DELETE, label);
        bg::spawn("recycle", move || {
            let (files, left) = copies.as_ref().map_or((files, Vec::new()), crate::duplicates::last_look);
            let asked = files.clone();
            // a phone or camera has no bin Daleris knows of: Windows asks and deletes
            let sent = if files.iter().any(|f| fsx::is_shell(f)) { crate::recycle::Sent { rest: files, ..Default::default() } } else { crate::recycle::send(&files) };
            let mut no_bin = super::ops::Erase::on_its_drive(sent.no_bin);
            no_bin.copies = copies;
            if sent.rest.is_empty() {
                let _ = tx.send(Msg::Recycled { busy, asked, left, gone: sent.gone, no_bin, result: Ok(()) });
                ctx.request_repaint();
                return;
            }
            log::info!("{} left for the system to put in the bin", sent.rest.len());
            shell::file_op(Op::Recycle, sent.rest.clone(), None, move |result| {
                let gone = if result.is_ok() { [sent.gone, sent.rest].concat() } else { sent.gone };
                let _ = tx.send(Msg::Recycled { busy, asked, left, gone, no_bin, result });
                ctx.request_repaint();
            });
        });
    }

    fn commit_rename(&mut self, t: &mut Tab, r: Rename) {
        let old = r.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let Some(new) = new_name(&r.buf, &old) else { return };
        if new.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) {
            self.toast(tr("A file name can't contain any of these characters: \\ / : * ? \" < > |"), true);
            return;
        }
        // on a phone or camera, Windows renames it, and the list shows the new name once it's read again
        #[cfg(windows)]
        if fsx::is_shell(&r.path) {
            let (from, to, tx, ctx) = (r.path.clone(), new.clone(), self.tx.clone(), self.ctx.clone());
            bg::submit(&r.path, "rename", move || {
                let done = crate::shellns::rename(&from, &to).map_err(|e| trf!("Rename failed: {error}", error = e));
                let _ = tx.send(Msg::OpDone(done));
                ctx.request_repaint();
            });
            t.select_after_load = Some(new);
            return;
        }
        let (from, to) = (r.path.clone(), r.path.with_file_name(&new));
        let done = super::ops::Did::Rename(vec![(from.clone(), to.clone())]);
        let id = t.id;
        // never over something else of that name, which the system's rename would replace without a word
        self.away(&r.path.clone(), "rename", move || crate::fileops::rename_no_replace(&from, &to), move |app, renamed| match renamed {
            Ok(()) => {
                app.search_follows(Vec::new(), vec![(r.path.clone(), r.path.with_file_name(&new))]);
                app.with_tab(id, |app, t| {
                    if let super::ops::Did::Rename(steps) = &done {
                        t.renamed(steps);
                        ops::note_renames(steps);
                    }
                    app.did(done);
                    if !t.searching() && t.dir().is_some_and(|d| r.path.parent().is_some_and(|p| fsx::same_path(p, d))) {
                        t.sel.clear();
                        t.sel.insert(new.clone());
                        t.select_after_load = Some(new);
                        app.start_load(t, true);
                    }
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let folder = app.tabs.iter().any(|t| t.id == id && t.entries.iter().any(|e| e.is_dir && e.name.eq_ignore_ascii_case(&new)));
                let taken = if folder { tr("There's already a folder with this name") } else { tr("There's already a file with this name") };
                app.toast(trf!("Rename failed: {error}", error = taken), true);
            }
            Err(e) => app.toast(trf!("Rename failed: {error}", error = e), true),
        });
    }

    /// A new folder (`what` None) or file, named so it doesn't clash, then renamed by the person.
    fn create_new(&mut self, t: &mut Tab, dir: &Path, what: Option<Template>) {
        let folder = what.is_none();
        let full = what.as_ref().map(|w| w.name.clone()).unwrap_or_else(|| tr("New folder").into());
        let (base, ext) = match full.rfind('.') {
            Some(i) if !folder && i > 0 => (full[..i].to_string(), full[i..].to_string()),
            _ => (full.clone(), String::new()),
        };
        let mut name = format!("{base}{ext}");
        let mut k = 2;
        // what's in the list is what's there, and asking the disk could take as long as a server takes to not answer
        let taken: HashSet<&str> = t.entries.iter().map(|e| &*e.lower).collect();
        while taken.contains(name.to_lowercase().as_str()) {
            name = format!("{base} ({k}){ext}");
            k += 1;
        }
        drop(taken);
        let p = dir.join(&name);
        let how = what.map(|w| w.how);
        let far = fsx::is_remote(dir);
        if far && matches!(how, Some(How::Command(_) | How::Shortcut)) {
            self.toast(tr("This can't be made on a server"), true);
            return;
        }
        // a program that makes it shows its own window, and the file turns up when it's done
        if let Some(How::Command(cmd)) = &how {
            let (prog, args) = crate::newitems::command_line(cmd, &p);
            shell::run_program(&prog, &args, dir);
            return;
        }
        // on a phone or camera, Windows makes it: a folder, or a file copied over from one made here
        #[cfg(windows)]
        if fsx::is_shell(dir) {
            let bytes: Option<Vec<u8>> = match how {
                None => None,
                Some(How::Bytes(b)) => Some(b),
                Some(How::CopyOf(f)) => match std::fs::read(&f) {
                    Ok(b) => Some(b),
                    Err(e) => {
                        self.toast(trf!("Couldn't create it: {error}", error = e), true);
                        return;
                    }
                },
                Some(How::Shortcut) | Some(How::Command(_)) => {
                    self.toast(tr("This can't be made on a phone or camera"), true);
                    return;
                }
                Some(How::Empty) => Some(Vec::new()),
            };
            let (d, n, tx, ctx) = (dir.to_path_buf(), name.clone(), self.tx.clone(), self.ctx.clone());
            bg::submit(dir, "new", move || {
                let made = match bytes {
                    None => crate::shellns::new_item(&d, &n, true),
                    Some(b) => {
                        let tmp = std::env::temp_dir().join(format!("daleris-new-{}", std::process::id()));
                        let _ = std::fs::create_dir_all(&tmp);
                        let f = tmp.join(&n);
                        let r = std::fs::write(&f, b).map_err(|e| e.to_string()).and_then(|()| crate::shellns::run(crate::shellns::ShellOp::Copy, std::slice::from_ref(&f), Some(&d), None, true));
                        let _ = std::fs::remove_dir_all(&tmp);
                        r
                    }
                };
                let _ = tx.send(Msg::OpDone(made.map_err(|e| trf!("Couldn't create it: {error}", error = e))));
                ctx.request_repaint();
            });
            // named by the person once it shows up, as here
            t.select_after_load = Some(name.clone());
            t.rename = Some(Rename { key: name.clone(), path: p, buf: name, focus: true });
            return;
        }
        let shortcut = matches!(how, Some(How::Shortcut));
        let target = p.clone();
        let (id, folder) = (t.id, dir.to_path_buf());
        let make = move || {
            use std::io::Write;
            // the list can be behind the disk: a file of that name made meanwhile is never written over
            let fresh = || std::fs::OpenOptions::new().write(true).create_new(true).open(&target);
            let made = match how {
                None if far => crate::remote::make_dir(&target),
                Some(How::Bytes(b)) if far => crate::remote::make_file(&target, &b),
                Some(How::CopyOf(f)) if far => std::fs::read(f).and_then(|b| crate::remote::make_file(&target, &b)),
                Some(_) if far => crate::remote::make_file(&target, &[]),
                None => std::fs::create_dir(&target),
                Some(How::Bytes(b)) => fresh().and_then(|mut f| f.write_all(&b)),
                Some(How::CopyOf(f)) => std::fs::File::open(f).and_then(|mut from| std::io::copy(&mut from, &mut fresh()?).map(|_| ())),
                Some(_) => fresh().map(|_| ()),
            };
            made.map(|()| fsx::stat(&target))
        };
        self.away(dir, "new", make, move |app, made| {
            let entry = match made {
                Ok(entry) => entry,
                Err(e) => return app.toast(trf!("Couldn't create it: {error}", error = e), true),
            };
            crate::history::note_aside(crate::history::Deed::New, vec![p.clone()], Vec::new());
            app.search_follows(vec![p.clone()], Vec::new());
            // Windows's wizard asks what it points to and names it
            if shortcut {
                let (prog, args) = crate::newitems::command_line("rundll32.exe appwiz.cpl,NewLinkHere %1", &p); // i18n-ignore: a command line
                shell::run_program(&prog, &args, &folder);
                return;
            }
            app.with_tab(id, |app, t| {
                if !t.dir().is_some_and(|d| fsx::same_path(d, &folder)) {
                    return;
                }
                // unless the folder was read again in the meantime
                if let Some(e) = entry.filter(|e| !t.entries.iter().any(|x| x.name == e.name)) {
                    t.entries.push(e);
                    t.order_for = None;
                }
                t.select_after_load = Some(name.clone());
                app.rebuild_view(t);
                t.rename = Some(Rename { key: name.clone(), path: p, buf: name, focus: true });
            });
        });
    }
}

pub(super) fn display_name(row: &Row, show_ext: bool) -> String {
    if show_ext || row.is_dir || row.ext.is_empty() || row.name.len() <= row.ext.len() + 1 {
        row.name.clone()
    } else {
        row.name[..row.name.len() - row.ext.len() - 1].to_string()
    }
}

/// `%APPDATA%\x` and `~\x` in the address bar.
pub(super) fn expand_env(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(a) = rest.find('%') {
        out.push_str(&rest[..a]);
        let after = &rest[a + 1..];
        match after.find('%') {
            Some(b) => {
                let var = &after[..b];
                match std::env::var(var) {
                    Ok(v) => out.push_str(&v),
                    Err(_) => out.push_str(&format!("%{var}%")),
                }
                rest = &after[b + 1..];
            }
            None => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    if let Some(r) = out.strip_prefix('~') {
        if let Some(h) = std::env::var_os("USERPROFILE") {
            return format!("{}{}", h.to_string_lossy(), r);
        }
    }
    out
}

pub(super) fn load_preview(p: &Path, e: &Entry) -> PvContent {
    if e.is_dir {
        let (mut files, mut dirs, mut size) = (0usize, 0usize, 0u64);
        let cancel = AtomicBool::new(false);
        let read = fsx::list_dir(p, &cancel, |b| {
            for x in b {
                if x.is_dir {
                    dirs += 1;
                } else {
                    files += 1;
                    size += x.size;
                }
            }
        });
        // one that can't be read isn't shown as an empty one
        return if read.is_ok() { PvContent::Folder { files, dirs, size } } else { PvContent::Binary };
    }
    // never read an online-only file: that would download it
    if e.attrs & (fsx::A_RECALL_ON_DATA | fsx::A_OFFLINE) != 0 {
        return PvContent::CloudOnly;
    }
    if !is_text_ext(e.ext()) || e.size > 64 * 1024 * 1024 {
        return PvContent::Binary;
    }
    use std::io::Read;
    let Ok(f) = crate::util::open_plain(p) else { return PvContent::Binary };
    let limit = 96 * 1024;
    let mut buf = Vec::with_capacity(limit);
    let _ = f.take(limit as u64 + 1).read_to_end(&mut buf);
    if buf.iter().take(8192).any(|&b| b == 0) {
        return PvContent::Binary;
    }
    let mut truncated = buf.len() > limit;
    buf.truncate(limit);
    let mut text = String::from_utf8_lossy(&buf).replace("\r\n", "\n").replace('\t', "    ");
    let lines = text.lines().count();
    if lines > 1500 {
        let cut: usize = text.lines().take(1500).map(|l| l.len() + 1).sum();
        text.truncate(cut.min(text.len()));
        truncated = true;
    }
    PvContent::Text { text, truncated, lines }
}

pub(super) fn save_png(path: &Path, img: &egui::ColorImage) -> std::io::Result<()> {
    let f = std::fs::File::create(path)?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(f), img.size[0] as u32, img.size[1] as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().map_err(std::io::Error::other)?;
    let bytes: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_srgba_unmultiplied()).collect();
    w.write_image_data(&bytes).map_err(std::io::Error::other)?;
    Ok(())
}

/// What Daleris does itself when it's chosen in Windows's menu for `items`, which are what's selected; none for the
/// folder's own menu.
pub(super) fn own_act(chosen: shell::MenuOutcome, items: &[PathBuf]) -> Option<Act> {
    use shell::MenuOutcome as M;
    Some(match chosen {
        M::Rename => Act::StartRename,
        M::Cut => Act::Cut,
        M::Copy => Act::Copy,
        M::Delete(for_good) => Act::Delete(for_good),
        M::Paste => match items {
            [] => Act::Paste,
            [into, ..] => Act::PasteInto(into.clone()),
        },
        M::Nothing | M::Invoked => return None,
    })
}

/// Daleris's own text document, there whatever the system offers.
fn text_document() -> Template {
    // the name a new one gets is in the language shown, as Windows names its own
    Template { label: tr("Text document").into(), name: tr("New Text Document.txt").into(), how: How::Empty }
}

impl App {
    /// A tab let go of off the strip: Windows says what's under the pointer. Over another Daleris window, that one
    /// takes it; anywhere else, it gets a window of its own there. The last tab only moves to another window.
    #[cfg(windows)]
    fn tab_out(&mut self, i: usize, loc: Loc) {
        use crate::integration::TabLanding;
        use daleris_integration::pipe::Request;
        let request = match &loc {
            Loc::Dir(p) => Request::Open(p.clone().into_os_string()),
            Loc::ThisPc => Request::ThisPc,
            Loc::Settings | Loc::Downloads | Loc::Duplicates => return,
        };
        match crate::integration::tab_landing() {
            TabLanding::Here => {}
            TabLanding::Window(pid) => {
                if crate::integration::hand_tab_to(pid, &request) {
                    // the last tab leaving takes the window with it
                    self.tab_left(i);
                } else {
                    self.toast(tr("That window didn't take the tab. It may be running as administrator."), true);
                }
            }
            TabLanding::Desktop(x, y) => {
                let ppp = self.ctx.pixels_per_point();
                if self.tabs.len() > 1 && self.new_window_with(&loc, Some(pos2(x as f32 / ppp, y as f32 / ppp)), None) {
                    self.tab_left(i);
                }
            }
        }
    }

    /// A tab that went to another window leaves this one. It isn't closed: there's nothing to open again.
    fn tab_left(&mut self, i: usize) {
        let more = self.tabs.len() > 1;
        self.apply(Act::CloseTab(i));
        if more {
            self.closed.pop();
        }
    }

    /// Off Windows there's no asking what's under the pointer: off this window, the tab gets a window of its own.
    #[cfg(not(windows))]
    fn tab_out(&mut self, i: usize, loc: Loc) {
        let outside = self.ctx.input(|inp| inp.pointer.latest_pos()).is_none_or(|p| !self.ctx.content_rect().contains(p));
        if outside && self.tabs.len() > 1 && !loc.is_page() && self.new_window_with(&loc, None, None) {
            self.tab_left(i);
        }
    }

    /// Out of the folders of a drive that's gone; one that stayed is watched again.
    pub(super) fn ejected(&mut self, drive: Drive, result: Result<(), crate::eject::Refused>) {
        self.ejecting.retain(|l| *l != drive.letter);
        for i in 0..self.tabs.len() {
            if self.tabs[i].dir().is_some_and(|p| fsx::is_under(p, &drive.root)) {
                let mut t = std::mem::replace(&mut self.tabs[i], Tab::new(0, Loc::ThisPc));
                if result.is_ok() {
                    self.navigate(&mut t, Loc::ThisPc);
                } else {
                    self.start_load(&mut t, true);
                }
                self.tabs[i] = t;
            }
        }
        let name = drive.title();
        match result {
            Ok(()) if drive.kind == DriveKind::Optical => {}
            Ok(()) => self.toast(trf!("{name} can be taken out now", name = name), false),
            Err(crate::eject::Refused::InUse) => self.toast(trf!("{name} is still in use. Close what's open on it and try again", name = name), true),
            Err(crate::eject::Refused::Other) => self.toast(trf!("{name} couldn't be ejected", name = name), true),
        }
        self.look_at_drives(true);
    }

    /// Moves every tab but the one in front to a window of its own. Settings and Downloads have none: the one in front stays
    /// here, on top of the folder beside it, which Back leads to.
    fn tabs_to_windows(&mut self) {
        // the new windows read the settings file, and are to find "No tabs" in it
        Settings::saved();
        let mut front = self.tabs.remove(self.active);
        if front.loc.is_page() && !self.tabs.is_empty() {
            let below = self.tabs.remove(self.active.saturating_sub(1));
            let mut back = below.back;
            back.push(below.loc);
            back.append(&mut front.back);
            front.back = back;
        }
        // one that couldn't get a window stays a tab
        let rest = std::mem::take(&mut self.tabs);
        self.tabs = rest.into_iter().filter(|t| !self.new_window_with(&t.loc, None, None)).collect();
        self.tabs.insert(0, front);
        self.active = 0;
    }

    /// Starts another Daleris window showing `loc`, its top left near `at`, in points, when given.
    pub(super) fn new_window_with(&self, loc: &Loc, at: Option<egui::Pos2>, search: Option<&str>) -> bool {
        let Some(exe) = crate::update::program() else { return false };
        let mut c = std::process::Command::new(exe);
        c.arg("--new-window");
        match loc {
            Loc::Dir(p) => {
                c.arg("--path").arg(p);
            }
            Loc::ThisPc => {
                c.arg("--this-pc");
            }
            Loc::Settings | Loc::Downloads | Loc::Duplicates => return false,
        }
        if let Some(p) = at {
            c.arg("--at").arg(format!("{},{}", p.x.round(), p.y.round()));
        }
        if let Some(id) = search {
            c.arg("--search").arg(id);
        }
        c.spawn().map(bg::let_go).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_nobody_changed_stays_with_its_spaces() {
        assert_eq!((new_name(" leading.txt", " leading.txt"), new_name("trailing ", "trailing ")), (None, None));
        assert_eq!((new_name("  ", "a"), new_name("a ", "a")), (None, None));
        assert_eq!((new_name(" b ", "a"), new_name("leading.txt", " leading.txt")), (Some("b".into()), Some("leading.txt".into())));
    }
}
