//! Two folders side by side. Each pane shows one of the tabs, and the one in front has the toolbar, the shortcuts and
//! the menus: a click in the other brings that one to the front first. Choosing a tab that's in neither shows it in the
//! pane in front.

use super::*;

pub(super) struct Panes {
    /// the tabs they show, left and right
    ids: [u64; 2],
    /// which one is in front
    front: usize,
    /// the part of the width the left one has
    share: f32,
    /// a tab opened for a pane, which goes when the panes do
    made: Option<u64>,
    /// where the one that isn't in front was drawn last
    behind: Option<Rect>,
}

impl Panes {
    /// Follows what happened to the tabs: `active` is the one in front now, `there` says which still exist. False when
    /// one of the two is gone, and with it the panes.
    fn follow(&mut self, active: u64, there: impl Fn(u64) -> bool) -> bool {
        if self.ids[1 - self.front] == active {
            self.front = 1 - self.front;
        } else if self.ids[self.front] != active {
            // its own tab was closed: what's in front now isn't something the person chose for the pane
            if !there(self.ids[self.front]) {
                return false;
            }
            self.ids[self.front] = active;
        }
        there(self.ids[1 - self.front])
    }

    fn other(&self) -> u64 {
        self.ids[1 - self.front]
    }
}

impl App {
    /// Opens the second pane with `loc`, the folder in front if there's none, or puts it away.
    pub(super) fn set_panes(&mut self, on: bool, loc: Option<Loc>) {
        let Some(p) = self.panes.take() else {
            if on && self.picker.is_none() && !self.tabs[self.active].loc.is_page() {
                let left = self.tabs[self.active].id;
                let loc = loc.unwrap_or_else(|| self.tabs[self.active].loc.clone());
                let mut t = Tab::new(self.next_id, loc);
                self.next_id += 1;
                if !self.settings.nested_search {
                    t.scope = Scope::ThisFolder;
                }
                let right = t.id;
                self.start_load(&mut t, false);
                self.tabs.insert(self.active + 1, t);
                self.panes = Some(Panes { ids: [left, right], front: 0, share: 0.5, made: Some(right), behind: None });
            }
            return;
        };
        if on {
            self.panes = Some(p);
            return;
        }
        // the folder in front stays. The other goes when it was only there for the pane, or when there are no tabs to
        // keep it in
        let front = self.tabs[self.active].id;
        if let Some(i) = self.tabs.iter().position(|t| t.id == p.other() && (p.made == Some(t.id) || self.settings.no_tabs)) {
            let gone = self.tabs.remove(i);
            self.search_closed(&gone);
            self.active = self.tabs.iter().position(|t| t.id == front).unwrap_or(0);
        }
    }

    /// F6: to the other pane, which opens if there's none.
    pub(super) fn next_pane(&mut self) {
        match self.panes.as_ref().map(Panes::other) {
            Some(id) => self.bring_pane(id),
            None => {
                self.set_panes(true, None);
                self.keep_panes_setting();
            }
        }
    }

    pub(super) fn keep_panes_setting(&mut self) {
        self.settings.two_panes = self.panes.is_some();
        self.save_settings();
    }

    fn bring_pane(&mut self, id: u64) {
        // a name being typed belongs to the pane it's in
        if self.tabs[self.active].rename.is_some() {
            self.apply(Act::CommitRename);
        }
        if let Some(i) = self.tabs.iter().position(|t| t.id == id) {
            self.active = i;
            self.tabs[i].dirty = true;
        }
    }

    /// The tab of the other pane, at the start of a frame. A press in it has brought it to the
    /// front by then, so that whatever the press does happens there.
    pub(super) fn other_pane(&mut self, ctx: &egui::Context) -> Option<u64> {
        if self.panes.is_none() || self.tabs[self.active].loc.is_page() {
            return None;
        }
        let taken = self.popup.is_some() || self.op_dialog_open() || self.quick_look.is_some();
        let behind = self.panes.as_ref().and_then(|p| p.behind).filter(|_| !taken);
        // files from another program come without a press
        let (pressed, at) = ctx.input(|i| (i.pointer.any_pressed() || !i.raw.dropped_files.is_empty(), i.pointer.interact_pos()));
        // something open over the pane, such as a list of choices, has the press
        let covered = |p: egui::Pos2| ctx.layer_id_at(p).is_some_and(|l| l.order != egui::Order::Background);
        if pressed && behind.zip(at).is_some_and(|(r, p)| r.contains(p) && !covered(p)) {
            let id = self.panes.as_ref()?.other();
            self.bring_pane(id);
        }
        let (active, ids) = (self.tabs[self.active].id, self.tabs.iter().map(|t| t.id).collect::<Vec<_>>());
        if !self.panes.as_mut()?.follow(active, |id| ids.contains(&id)) {
            self.panes = None;
            return None;
        }
        self.panes.as_ref().map(Panes::other)
    }

    /// The folder the other pane shows, for copying across.
    pub(super) fn across(&self) -> Option<PathBuf> {
        let id = self.panes.as_ref()?.other();
        let t = self.tabs.iter().find(|t| t.id == id)?;
        t.dir().filter(|_| !archives::in_archive(t)).map(Path::to_path_buf)
    }

    /// Both lists, each under a line that says where it is.
    pub(super) fn panes_ui(&mut self, ui: &mut Ui, front: &mut Tab, behind: &mut Tab) {
        let (gap, head_h) = by_look((5.0, 30.0), (shapes::GAP, 32.0));
        // below the bars both begin at the same height, whichever the front sheet reaches up to
        let all = ui.max_rect();
        let all = all.with_min_y(all.top() + by_look(0.0, shapes::GAP));
        let Some((side, share)) = self.panes.as_ref().map(|p| (p.front, p.share)) else { return };
        let least = (160.0 / all.width().max(1.0)).min(0.5);
        let x = all.left() + ((all.width() - gap) * share.clamp(least, 1.0 - least)).round();
        let bar = Rect::from_min_max(pos2(x, all.top()), pos2(x + gap, all.bottom()));
        let grip = ui.interact(bar, ui.scope_id().with("pane-grip"), Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
        if !own() {
            ui.painter().vline(bar.center().x, bar.y_range(), Stroke::new(1.0_f32, if grip.hovered() || grip.dragged() { ACCENT() } else { LINE() }));
        } else {
            let along = egui::Rangef::new(ui.max_rect().top(), self.list_area.bottom());
            ui.scope(|ui| {
                ui.set_clip_rect(ui.ctx().content_rect());
                shapes::divider(ui, grip.id, bar.center().x, along, side == 1, false, (grip.hovered(), grip.dragged()));
            });
        }
        if let (true, Some(p)) = (grip.dragged(), grip.interact_pointer_pos()) {
            self.panes.iter_mut().for_each(|s| s.share = ((p.x - all.left()) / all.width()).clamp(least, 1.0 - least));
        } else if grip.double_clicked() {
            self.panes.iter_mut().for_each(|s| s.share = 0.5);
        }
        let rects = [Rect::from_min_max(all.min, pos2(bar.left(), all.bottom())), Rect::from_min_max(pos2(bar.right(), all.top()), all.max)];
        if own() {
            // the pane in front is part of the front sheet, the other one a sheet beside it
            let down = |r: Rect| r.with_max_y(self.list_area.bottom());
            self.front_pane = Some(down(rects[side]).with_min_y(ui.max_rect().top()));
            ui.painter().with_clip_rect(ui.ctx().content_rect()).rect_filled(down(rects[1 - side]), CornerRadius::same(16), SIDE());
        }
        for (n, rect) in rects.into_iter().enumerate() {
            let t = if n == side { &mut *front } else { &mut *behind };
            ui.scope_builder(egui::UiBuilder::new().max_rect(rect).id_salt(("pane", n)), |ui| {
                ui.set_clip_rect(rect);
                let head = Rect::from_min_size(rect.min, vec2(rect.width(), head_h));
                if !own() {
                    ui.painter().hline(head.x_range(), head.bottom(), Stroke::new(1.0_f32, LINE()));
                }
                if n == side && !own() {
                    ui.painter().rect_filled(Rect::from_min_size(head.min, vec2(head.width(), 2.0)), CornerRadius::ZERO, ACCENT());
                }
                let resp = ui.interact(head, ui.scope_id().with("head"), Sense::hover());
                self.place_icon(ui, Rect::from_center_size(head.left_center() + vec2(18.0, 1.0), vec2(16.0, 16.0)), &t.loc);
                let title = if t.searching() { trf!("Search: {query}", query = t.query) } else { chrome::loc_title(&t.loc) };
                let colour = if n == side { TEXT() } else { DIM() };
                let g = truncated(ui, &title, FontId::proportional(13.0), colour, (head.width() - 44.0).max(0.0));
                ui.painter().galley(pos2(head.left() + 32.0, head.center().y + 1.0 - g.size().y / 2.0), g, colour);
                if let Some(d) = t.dir() {
                    let d = d.to_path_buf();
                    let place = fsx::readable(&d);
                    let resp = resp.on_hover_text(place);
                    self.drop_zone(ui, &resp, &d);
                }
                let body = Rect::from_min_max(pos2(rect.left(), head.bottom() + 1.0), rect.max);
                ui.scope_builder(egui::UiBuilder::new().max_rect(body).id_salt("list"), |ui| {
                    ui.set_clip_rect(body);
                    self.list_ui(ui, t);
                });
            });
        }
        self.panes.iter_mut().for_each(|p| p.behind = Some(rects[1 - side]));
    }

    /// A tab's list, however it's shown.
    pub(super) fn list_ui(&mut self, ui: &mut Ui, t: &mut Tab) {
        if t.loc == Loc::ThisPc && !t.searching() {
            self.this_pc(ui);
        } else {
            match self.settings.view {
                View::Details => self.details(ui, t),
                View::Icons => self.grid(ui, t),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panes_follow_the_tabs() {
        let new = || Panes { ids: [1, 2], front: 0, share: 0.5, made: Some(2), behind: None };
        let go = |p: &mut Panes, active: u64, tabs: &[u64]| p.follow(active, |id| tabs.contains(&id));
        let mut p = new();
        assert!(go(&mut p, 1, &[1, 2, 3]) && p.ids == [1, 2]);
        assert!(go(&mut p, 2, &[1, 2, 3]) && p.front == 1 && p.ids == [1, 2], "the other pane's tab brings that pane to the front");
        assert!(go(&mut p, 3, &[1, 2, 3]) && p.ids == [1, 3], "a third one shows in the pane in front");
        assert!(!go(&mut p, 3, &[2, 3]), "the other pane's tab was closed");
        let mut p = new();
        assert!(!go(&mut p, 3, &[2, 3]), "the one in front was closed");
        let mut p = new();
        assert!(!go(&mut p, 2, &[2]), "and nothing else is left");
    }
}
