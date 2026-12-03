use super::*;
use teams_model::sidebar::SidebarTree;

/// The key of the sidebar's section of suggested drafts.
const DRAFTS_SECTION: &str = "__drafts";

impl AppRoot {
    /// See [`Look::name_clip`].
    pub(super) fn name_clip<E: Styled>(&self, e: E) -> E {
        self.look().name_clip(e)
    }

    /// See [`Look::shown_name`].
    pub(super) fn shown_name(&self, name: &str) -> String {
        self.look().shown_name(name)
    }

    /// See [`Look::chat_title_el`].
    pub(super) fn chat_title_el(&self, chat: &ChatVm) -> AnyElement {
        self.look().chat_title_el(chat)
    }

    pub(super) fn expanded_or(&self, key: &str, default: bool) -> bool {
        self.expanded.get(key).copied().unwrap_or(default)
    }

    /// `default` must match what the row's renderer assumes for an unset key,
    /// otherwise the first click just writes the current state (a visual no-op).
    pub(in crate::ui) fn toggle(&mut self, key: &str, default: bool, cx: &mut Context<Self>) {
        let cur = self.expanded_or(key, default);
        self.expanded.insert(key.to_string(), !cur);
        self.persist_sidebar();
        cx.notify();
    }

    /// Flatten the chat sidebar tree into virtualizable rows.
    /// The sidebar as a cached child view: push this frame's snapshot (it
    /// re-renders only if that changed), nudge it when its list moved, and in
    /// `TEAMS_DEBUG_FRAMES` mode outline it for a moment after it re-rendered,
    /// react-scan style, so cache misses are visible.
    pub(super) fn render_sidebar_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let data = self.sidebar_data();
        if self.sidebar_reveal_pending.is_some() {
            self.reveal_pending_in_sidebar(&data.rows);
        }
        let offset = self.sidebar_scroll.base_handle().offset().y;
        let moved = offset != self.sidebar_offset_seen;
        self.sidebar_offset_seen = offset;
        let w = self.prefs.sidebar_w;
        self.sidebar.update(cx, |v, cx| {
            v.set_width(w, cx);
            v.set_data(data, cx);
            if moved {
                v.refresh(cx);
            }
        });
        let debug = std::env::var_os("TEAMS_DEBUG_FRAMES").is_some();
        let rendered_recently = debug && self.sidebar.read(cx).last_render.elapsed() < Duration::from_millis(300);
        div()
            .relative()
            .w(px(w))
            .h_full()
            .flex_none()
            .child(self.sidebar.clone().cached(gpui::StyleRefinement::default().w(px(w)).h_full()))
            .child(self.resize_handle(resize::SidePanel::Sidebar, cx))
            .when(rendered_recently, |d| {
                d.child(div().absolute().inset_0().border_2().border_color(gpui::rgba(0xff5500cc)))
            })
            .into_any_element()
    }

    /// Keep the launcher icon's badge at the number of unread chats and
    /// channels plus unseen activity, sent only when it changes.
    /// What the launcher's badge counts, and the sidebar's bell dots: the
    /// unread chats the sidebar shows (a new message lifts an old chat into
    /// the shown part of Recent, so nothing that matters is missed, while
    /// years-old meeting chats nobody opened don't add up to a number),
    /// the unread activity, and the followed threads with unread replies.
    pub(super) fn unread_badge_count(&self) -> u64 {
        (self.unread_chats().len() + self.activity_unread() + self.followed_threads.iter().filter(|f| f.unread).count()) as u64
    }

    /// The unread chats the badge counts (see [`Self::unread_badge_count`]),
    /// newest first.
    pub(super) fn unread_chats(&self) -> Vec<&ChatVm> {
        let mut seen: HashSet<&str> = HashSet::new();
        let mut chats: Vec<&ChatVm> = self
            .folders
            .iter()
            .flat_map(|f| f.chats.iter())
            .chain(self.recent.iter().take(self.recent_shown))
            .chain(self.teams.iter().flat_map(|t| t.channels.iter()))
            .filter(|c| c.unread && !c.muted && !self.locally_muted(&c.id) && seen.insert(c.id.as_str()))
            .collect();
        chats.sort_by(|a, b| b.last_time.cmp(&a.last_time));
        chats
    }

    pub(super) fn update_badge(&mut self) {
        let count = self.unread_badge_count();
        if self.badge_shown == Some(count) {
            return;
        }
        self.badge_shown = Some(count);
        #[cfg(target_os = "linux")]
        self.rt.spawn(async move {
            if let Err(e) = crate::badge::set_count(count).await {
                log::debug!("launcher badge: {e:#}");
            }
        });
        // AppKit's Dock tile is set here, on the UI (main) thread.
        #[cfg(target_os = "macos")]
        if let Err(e) = crate::badge::set_count(count) {
            log::debug!("Dock badge: {e:#}");
        }
    }

    /// The sidebar's snapshot for this frame; see [`SidebarView`].
    pub(super) fn sidebar_data(&self) -> SidebarData {
        use crate::ui::sidebar::SidebarSpace;
        // (Beside the Activity feed the list is what is unread, of every
        // space: yours and the teams' together.)
        let unread_only = self.sidebar_unread_only();
        let space = if unread_only { SidebarSpace::Home } else { self.shown_space() };
        let home = space == SidebarSpace::Home;
        // (Filtering, the list is the matches alone. Beside the feed, what
        // is waiting on you is in the feed.)
        let (waiting, waiting_more) = if home && !unread_only && !self.sidebar_filter_active() { self.waiting_rows(4) } else { (Vec::new(), 0) };
        SidebarData {
            rows: self.sidebar_rows(),
            unread_only,
            team_name: match &space {
                SidebarSpace::Team(id) => self.teams.iter().find(|team| &team.id == id).map(|team| team.name.clone()),
                SidebarSpace::Home => None,
            },
            waiting,
            waiting_more,
            waiting_in: self.waiting_by_conversation(),
            selected: chat!(self).selected.clone(),
            chat_view: self.view == AppView::Chat,
            calendar_active: self.view == AppView::Calendar,
            mini_month: (home && self.view == AppView::Calendar).then(|| self.mini_month()),
            activity_active: self.view == AppView::Activity,
            recordings_active: self.view == AppView::Recordings,
            // The bell's dot: something a tab lists, or a meeting card in
            // the stack (a snoozed one is out of sight, so out of the dot).
            activity_badge: self.unread_badge_count() > 0 || self.meeting_alerts.iter().any(|a| a.snoozed_until.is_none()),
            activity_count: self.activity_unread(),
            space,
            agenda_upcoming: self.agenda_from() == super::calendar::cal_now().date_naive(),
            // The agenda takes the list's place under the month, when asked for.
            agenda: (home && self.view == AppView::Calendar && self.prefs.calendar_agenda_open).then(|| self.today_agenda()),
            // The days the agenda covers: the ones the grid shows (from
            // today, where today is among them).
            agenda_span: {
                let (_, last) = self.cal_range();
                let day = self.agenda_from();
                // The days it covers ("Tue, Nov 10 – Fri, Nov 13"), beside its name.
                let last = last - chrono::Duration::days(1);
                // (From today it is what is left: "from now", said so.)
                if day == super::calendar::cal_now().date_naive() {
                    if day == last { "from now, today".to_string() } else { format!("from now to {}", last.format("%a, %b %-d")) }
                } else if day == last {
                    day.format("%a, %b %-d").to_string()
                } else {
                    format!("{} – {}", day.format("%a, %b %-d"), last.format("%a, %b %-d"))
                }
            },
            // Meetings about to start, which can't wait for a look at
            // Activity; the rest of the activity is there, the bell's dot
            // saying when it's new.
            activity_cards: self.meeting_cards(),
            search: self.sidebar_search.clone(),
            search_keys: self.prefs.keybindings.hint(crate::ui::keymap::Command::SidebarSearch),
            highlight: self.sidebar_filter_active().then(|| self.sidebar_matches().get(self.sidebar_filter_ix).map(|c| c.id.clone())).flatten(),
            look: self.look(),
            my_id: self.my_id.clone(),
            my_name: self.my_name.clone(),
            my_availability: self.my_presence.as_ref().and_then(|p| p.shown_availability()),
            presence: self.shown_presence(),
            // The calls known to be running: in the chats whose newest
            // messages were fetched, and in the one that is open.
            live: {
                let mut live = self.live_chats.clone();
                if let Some(open) = self.panes[Pane::Main as usize].selected.clone().filter(|_| self.open_chat_is_live()) {
                    live.insert(open);
                }
                live
            },
            loading: crate::ui::motion::past_delay(self.loading_chats_since),
        }
    }

    pub(in crate::ui) fn show_more_recent(&mut self, cx: &mut Context<Self>) {
        self.recent_shown += RECENT_PAGE;
        cx.notify();
    }

    /// The Activity and Calendar views have no list of conversations
    /// width in the other.
    /// The width the sidebar is, or is sliding to, beside the strip.
    pub(super) fn sidebar_target_w(&self) -> f32 {
        if self.sidebar_collapsed { 0. } else { self.prefs.sidebar_w }
    }

    /// The strip's width: none where the teams are listed in the sidebar.
    pub(super) fn strip_w(&self) -> f32 {
        if self.prefs.teams_in_sidebar { 0. } else { STRIP_W }
    }

    /// The space the sidebar shows: a team's while that team is still one
    /// of yours, else your own (which lists the teams too, where the
    /// sidebar has them instead of the strip).
    pub(super) fn shown_space(&self) -> crate::ui::sidebar::SidebarSpace {
        use crate::ui::sidebar::SidebarSpace;
        match &self.sidebar_space {
            SidebarSpace::Team(id) if !self.prefs.teams_in_sidebar && self.teams.iter().any(|team| &team.id == id) => self.sidebar_space.clone(),
            _ => SidebarSpace::Home,
        }
    }

    /// A tile of the strip pressed: the sidebar lists that space, from the
    /// top (and comes back, if it was put away). What the window shows
    /// stays until something in the list is opened.
    pub(in crate::ui) fn show_space(&mut self, space: crate::ui::sidebar::SidebarSpace, cx: &mut Context<Self>) {
        // A space's tile is the way to the chats: from another page (the
        // calendar, the recordings, what has happened) it goes back to
        // them. (First, as that brings the open chat's own space up.)
        if self.view != AppView::Chat {
            self.show_chat(cx);
        }
        if self.sidebar_space != space {
            // The space asked for, not the open conversation's.
            self.sidebar_reveal_pending = None;
            self.sidebar_scroll.base_handle().set_offset(gpui::point(px(0.), px(0.)));
        }
        self.sidebar_space = space;
        if self.sidebar_collapsed {
            self.toggle_chat_list(cx);
        }
        cx.notify();
    }

    /// Show or put away the list of conversations beside a chat.
    pub(in crate::ui) fn toggle_chat_list(&mut self, cx: &mut Context<Self>) {
        self.sidebar_slide = Some(WidthTween::new(self.sidebar_rendered_width));
        self.sidebar_collapsed = !self.sidebar_collapsed;
        cx.notify();
    }

    /// The strip down the window's leading edge, as Discord has one: you
    /// first (your chats, and what is waiting on you), then a tile for
    /// each team. A tile swaps what the sidebar lists; a bar at the
    /// strip's edge says something is new there, a number that something
    /// there names you.
    pub(super) fn render_strip(&self, cx: &mut Context<Self>) -> AnyElement {
        use crate::ui::sidebar::SidebarSpace;
        let t = Theme::current(cx);
        let ground = crate::theme::mix(t.sidebar, gpui::black(), if t.is_dark { 0.3 } else { 0.05 });
        let space = self.shown_space();
        let tile = |id: SharedString, lit: bool, unread: bool, count: usize, fill: Hsla, tip: SharedString, face: AnyElement| {
            div()
                .id(id)
                .a11y_toggle(tip.clone(), lit)
                .when(count > 0, |d| d.aria_description(format!("{count} waiting on you")))
                .relative()
                .w(px(STRIP_W))
                .h(px(46.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .active(|d| d.opacity(0.75))
                .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                // The bar at the strip's edge: tall beside the space
                // shown, a pip beside one with something new.
                .when(lit || unread, |d| {
                    d.child(
                        div()
                            .absolute()
                            .left_0()
                            .top(px(if lit { 9. } else { 18. }))
                            .w(px(4.))
                            .h(px(if lit { 28. } else { 10. }))
                            .rounded_tr(px(3.))
                            .rounded_br(px(3.))
                            .bg(t.text),
                    )
                })
                .child(
                    div()
                        .relative()
                        .size(px(38.))
                        // (A circle, squared off while its space is shown.)
                        .rounded(px(if lit { 12. } else { 19. }))
                        .bg(fill)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(face)
                        .when(count > 0, |d| {
                            d.child(
                                div()
                                    .absolute()
                                    .right(px(-5.))
                                    .bottom(px(-5.))
                                    .h(px(18.))
                                    .min_w(px(18.))
                                    .px(px(4.))
                                    .rounded_full()
                                    .bg(t.accent)
                                    .border_2()
                                    .border_color(ground)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(10.))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(t.on_action)
                                    .child(if count > 99 { "99+".to_string() } else { count.to_string() }),
                            )
                        }),
                )
        };
        // You: a chat of your own with something new is the pip, what is
        // waiting on you the number.
        // A tile is lit while its space's chats are what the window shows:
        // on another page (the calendar, the recordings, Activity) none
        // is, that page's own button being the one lit.
        let on_chats = self.view == AppView::Chat;
        let home_lit = on_chats && space == SidebarSpace::Home;
        // What is waiting on you is listed in the sidebar, under its own
        // count: your space shown, the sidebar out, and none of a filter's
        // matches, the calendar's agenda or what is unread beside the
        // Activity feed in the list's place.
        let waiting_listed = space == SidebarSpace::Home
            && !self.sidebar_collapsed
            && !self.sidebar_filter_active()
            && !(self.view == AppView::Calendar && self.prefs.calendar_agenda_open)
            && self.view != AppView::Activity;
        let chat_unread = self.unread_chats().iter().any(|c| !teams_model::is_channel(&c.id));
        let home = tile(
            "strip-home".into(),
            home_lit,
            chat_unread,
            // (The number is the list's own where the list is beside the
            // tile saying it: one count, not two side by side.)
            if waiting_listed { 0 } else { self.waiting_on_you().len() },
            crate::theme::mix(t.sidebar, t.text, if home_lit { 0.2 } else { 0.12 }),
            "Your chats".into(),
            icon("message-square", 18., t.text).into_any_element(),
        )
        .on_click(cx.listener(|this, _, _, cx| this.show_space(SidebarSpace::Home, cx)));
        // Each team's colour by its place among the teams (in the order of
        // their ids, so it keeps it): a golden-angle turn from the last, so
        // no two beside each other match, the lighter hues set darker.
        let labels = crate::ui::sidebar::team_tile_labels(&self.teams.iter().map(|team| self.shown_name(&team.name)).collect::<Vec<_>>());
        let mut ids: Vec<&String> = self.teams.iter().map(|team| &team.id).collect();
        ids.sort();
        let teams: Vec<AnyElement> = self
            .teams
            .iter()
            .zip(labels)
            .map(|(team, label)| {
                let hue = (ids.iter().position(|id| **id == team.id).unwrap_or(0) as f32 * 0.381_966).fract();
                let color = gpui::hsla(hue, 0.5, if (0.11..0.53).contains(&hue) { 0.36 } else { 0.45 }, 1.0);
                let lit = on_chats && space == SidebarSpace::Team(team.id.clone());
                let unread = !self.team_muted(&team.id) && team.channels.iter().any(|c| c.unread && !c.muted && !self.locally_muted(&c.id));
                let (id, menu_id) = (team.id.clone(), team.id.clone());
                tile(
                    SharedString::from(format!("strip-{}", team.id)),
                    lit,
                    unread,
                    self.waiting_in_team(team),
                    Hsla { a: if lit { 0.6 } else { 0.42 }, ..color },
                    SharedString::from(team.name.clone()),
                    div().text_size(px(11.5)).font_weight(FontWeight::BOLD).text_color(crate::theme::mix(color, t.text, 0.82)).child(label).into_any_element(),
                )
                .on_click(cx.listener(move |this, _, _, cx| this.show_space(SidebarSpace::Team(id.clone()), cx)))
                .on_mouse_down(
                    gpui::MouseButton::Right,
                    cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| this.open_sidebar_menu(menu_id.clone(), MenuTarget::Team, unread, e.position, cx)),
                )
                .into_any_element()
            })
            .collect();
        v_flex()
            .id("strip")
            .a11y_group("Spaces")
            .w(px(STRIP_W))
            .h_full()
            .flex_none()
            .bg(ground)
            .child(div().pt(px(5.)).child(home))
            .child(div().flex_none().mx_auto().my(px(4.)).w(px(26.)).h(px(2.)).rounded_full().bg(t.border_strong))
            .child(div().id("strip-teams").flex_1().min_h_0().overflow_y_scroll().pb(px(8.)).children(teams))
            .into_any_element()
    }

    pub(in crate::ui) fn sidebar_wheel(&mut self, e: &gpui::ScrollWheelEvent, window: gpui::Size<Pixels>, cx: &mut Context<Self>) {
        self.sidebar_smooth.on_wheel(&ScrollTarget::from(self.sidebar_scroll.base_handle()), e, window, true);
        cx.notify();
    }

    /// Child views render from snapshots and read the theme as a global, so
    /// a palette change has to tell them.
    pub(in crate::ui) fn refresh_child_views(&self, cx: &mut Context<Self>) {
        self.sidebar.update(cx, |v, cx| v.refresh(cx));
        self.refresh_composer_stylers(cx);
        self.refresh_composer(cx);
    }

    /// Chats and channels whose title has the sidebar field's text, chats
    /// first, for the list while filtering and for the keyboard.
    pub(super) fn sidebar_matches(&self) -> Vec<ChatVm> {
        self.sidebar_tree().matches()
    }

    fn sidebar_filter_active(&self) -> bool {
        !self.sidebar_filter.trim().is_empty()
    }

    pub(super) fn sidebar_filter_focused(&self, window: &Window, cx: &App) -> bool {
        self.sidebar_search.read(cx).focus_handle(cx).is_focused(window)
    }

    pub(in crate::ui) fn clear_sidebar_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_search.update(cx, |state, cx| state.set_value("", window, cx));
        self.sidebar_filter.clear();
        self.sidebar_filter_ix = 0;
        cx.notify();
    }

    /// Enter in the sidebar field: open the match the keyboard is on and
    /// clear the filter.
    pub(super) fn open_sidebar_match(&mut self, cx: &mut Context<Self>) {
        let matches = self.sidebar_matches();
        let Some(chat) = matches.get(self.sidebar_filter_ix.min(matches.len().saturating_sub(1))) else { return };
        let (id, title) = (chat.id.clone(), chat.title.clone());
        self.sidebar_filter_clear_pending = true;
        self.select_conversation(id, title, cx);
    }

    /// The sidebar's chat tree, for [`SidebarTree`]'s rows and matches.
    fn sidebar_tree(&self) -> SidebarTree<'_> {
        SidebarTree {
            folders: &self.folders,
            recent: &self.recent,
            teams: &self.teams,
            expanded: &self.expanded,
            recent_shown: self.recent_shown,
            filter: &self.sidebar_filter,
        }
    }

    /// Bring a conversation's sidebar row into view when it is out of view
    /// (a row in sight stays where it is): now, or once the list has it.
    pub(super) fn reveal_in_sidebar(&mut self, id: &str) {
        // A channel (or a thread in one) shows with the teams.
        let base = id.split(";messageid=").next().unwrap_or(id);
        self.sidebar_space = match self.channel_team(base) {
            Some(team) => {
                // Listed under its team in the sidebar: the team opened
                // for it, if it was folded.
                if self.prefs.teams_in_sidebar && !(self.expanded_or("__teams", true) && self.expanded_or(&team, false)) {
                    self.expanded.insert("__teams".into(), true);
                    self.expanded.insert(team.clone(), true);
                    self.persist_sidebar();
                }
                crate::ui::sidebar::SidebarSpace::Team(team)
            }
            None => crate::ui::sidebar::SidebarSpace::Home,
        };
        self.sidebar_reveal_pending = Some(id.to_string());
        self.reveal_pending_in_sidebar(&self.sidebar_rows());
    }

    /// The pending row, once it is listed and the list has been laid out:
    /// the list scrolled just far enough to show it, from the rows'
    /// heights (the list's own deferred scroll is spent on a frame drawn
    /// before the row was there).
    fn reveal_pending_in_sidebar(&mut self, rows: &[SideRow]) {
        let Some(id) = self.sidebar_reveal_pending.as_deref() else { return };
        let Some(ix) = rows.iter().position(|r| matches!(r, SideRow::Conv(c) | SideRow::Channel(c) if c.id == id)) else { return };
        let handle = self.sidebar_scroll.base_handle();
        let view = f32::from(handle.bounds().size.height);
        if view <= 0. {
            return;
        }
        let heights: Vec<f32> = rows.iter().map(crate::ui::sidebar::row_height).collect();
        let top: f32 = heights[..ix].iter().sum();
        let bottom = top + heights[ix];
        let shown = -f32::from(handle.offset().y);
        // Clear of the edges (where the list fades and the pinned heading
        // sits), or else moved to a third of the way down, starting on a
        // row so none is cut at the top.
        let margin = 32.;
        if top < shown + margin || bottom > shown + view - margin {
            let total: f32 = heights.iter().sum();
            let want = (top - view / 3.).clamp(0., (total - view).max(0.));
            let mut y = 0.;
            let mut first = 0;
            for h in &heights {
                if y + h > want {
                    break;
                }
                y += h;
                first += 1;
            }
            // Under a section's pinned heading, which covers the end of
            // the row above instead.
            let pinned = !matches!(rows.get(first), Some(SideRow::Section { .. })) && rows[..first].iter().any(|r| matches!(r, SideRow::Section { .. }));
            if pinned {
                y = (y - crate::ui::sidebar::PINNED_HEADING_H).max(0.);
            }
            handle.set_offset(gpui::point(px(0.), px(-y)));
        }
        self.sidebar_reveal_pending = None;
    }

    /// Whether the sidebar lists only what is unread: beside the Activity
    /// feed, as the calendar has its agenda there (a search still looks
    /// through everything).
    pub(super) fn sidebar_unread_only(&self) -> bool {
        self.view == AppView::Activity && !self.sidebar_filter_active()
    }

    /// The sidebar's rows beside the Activity feed: the chats with
    /// something unread or waiting on you, then each team's channels that
    /// have (under the team's name), each with its threads holding
    /// replies you haven't read. A row opens as it does in the full list.
    fn unread_rows(&self) -> Vec<SideRow> {
        let waiting = self.waiting_by_conversation();
        // Dev hook: `TEAMS_DEBUG_UNREAD_CHATS=<n>` counts the first n
        // chats as unread here, for a look at the list in a test copy.
        let pretend: HashSet<&str> = std::env::var("TEAMS_DEBUG_UNREAD_CHATS")
            .ok()
            .and_then(|n| n.parse::<usize>().ok())
            .map(|n| self.folders.iter().flat_map(|f| f.chats.iter()).chain(self.recent.iter()).take(n).map(|c| c.id.as_str()).collect())
            .unwrap_or_default();
        let lit = |c: &ChatVm| (c.unread && !c.muted && !self.locally_muted(&c.id)) || waiting.contains_key(&c.id) || pretend.contains(c.id.as_str());
        let mut seen: HashSet<&str> = HashSet::new();
        // (Of the recent ones, those the full list shows, as the bell's
        // dot counts them: further down are old meetings never opened.)
        let mut chats: Vec<&ChatVm> =
            self.folders.iter().flat_map(|f| f.chats.iter()).chain(self.recent.iter().take(self.recent_shown)).filter(|c| lit(c) && seen.insert(c.id.as_str())).collect();
        chats.sort_by(|a, b| b.last_time.cmp(&a.last_time));
        let mut rows: Vec<SideRow> = chats.into_iter().cloned().map(SideRow::Conv).collect();
        for team in &self.teams {
            if self.team_muted(&team.id) {
                continue;
            }
            let unread_thread = |c: &ChatVm| self.followed_threads.iter().any(|f| f.unread && f.channel_id == c.id && !f.root_id.is_empty());
            let channels: Vec<SideRow> = team.channels.iter().filter(|c| lit(c) || unread_thread(c)).cloned().map(SideRow::Channel).collect();
            if channels.is_empty() {
                continue;
            }
            let key = format!("__unread_{}", team.id);
            let expanded = self.expanded_or(&key, true);
            rows.push(SideRow::Section { key, label: team.name.clone(), expanded });
            if expanded {
                rows.extend(self.with_unread_threads(channels));
            }
        }
        rows
    }

    /// The sidebar list's rows: your chats, or the shown team's channels,
    /// or every match while filtering.
    pub(super) fn sidebar_rows(&self) -> Vec<SideRow> {
        use crate::ui::sidebar::SidebarSpace;
        if self.sidebar_unread_only() {
            return self.with_drafts(self.unread_rows());
        }
        if !self.sidebar_filter_active() {
            if let SidebarSpace::Team(id) = self.shown_space() {
                // (A channel muted here shown as the service's would be.)
                return self
                    .teams
                    .iter()
                    .find(|team| team.id == id)
                    .map(|team| {
                        self.with_active_threads(
                            team.channels
                                .iter()
                                .cloned()
                                .map(|mut channel| {
                                    channel.muted = channel.muted || self.locally_muted(&channel.id);
                                    SideRow::Channel(channel)
                                })
                                .collect(),
                        )
                    })
                    .unwrap_or_default();
            }
        }
        let mut rows = self.sidebar_tree().rows(&|id| self.locally_muted(id), &|id| self.team_muted(id));
        if self.sidebar_filter_active() {
            return rows;
        }
        // (The teams have the strip's tiles, unless the sidebar lists them.)
        if !self.prefs.teams_in_sidebar {
            if let Some(teams) = rows.iter().position(|r| matches!(r, SideRow::Section { key, .. } if key == "__teams")) {
                rows.truncate(teams);
            }
        }
        self.with_drafts(self.with_active_threads(rows))
    }

    /// Your own list with the chats a feed has drafts for at its head,
    /// under "Drafts": a section of the list as Pinned is, folded as one.
    fn with_drafts(&self, rows: Vec<SideRow>) -> Vec<SideRow> {
        let drafts = self.draft_rows();
        if drafts.is_empty() {
            return rows;
        }
        let expanded = self.expanded_or(DRAFTS_SECTION, true);
        let mut out = vec![SideRow::Section { key: DRAFTS_SECTION.into(), label: "Drafts".into(), expanded }];
        if expanded {
            out.extend(drafts.into_iter().map(SideRow::Draft));
        }
        out.extend(rows);
        out
    }

    /// The calendar's sidebar agenda: every meeting in the days shown,
    /// from today on when today is among them, each day in order (all-day
    /// ones first) under its heading, with the whole title and time range
    /// a narrow card in the grid can't hold.
    /// The first day the agenda lists: the first the grid shows, or
    /// today where today is among them (what is behind you is left out).
    fn agenda_from(&self) -> chrono::NaiveDate {
        let (first, last) = self.cal_range();
        let today = super::calendar::cal_now().date_naive();
        if (first..last).contains(&today) { today } else { first }
    }

    fn today_agenda(&self) -> Vec<crate::ui::sidebar::AgendaItem> {
        // (The grid's own clock, so the two agree about what is left today.)
        let now = super::calendar::cal_now();
        let today = now.date_naive();
        let (_, last) = self.cal_range();
        let from = self.agenda_from();
        let mut items = Vec::new();
        for day in from.iter_days().take_while(|d| *d < last) {
            let offset = (day - today).num_days();
            let mut events: Vec<&EventVm> = self.events.iter().filter(|e| e.start.is_some_and(|s| s.date_naive() == day)).collect();
            // (What was cancelled after what is still on: the day's first
            // rows are the ones to act on.)
            events.sort_by_key(|e| (e.cancelled, !e.all_day, e.start));
            events.dedup_by(|a, b| a.id == b.id);
            let heading = match offset {
                0 => "Today".to_string(),
                1 => format!("Tomorrow · {}", day.format("%a, %b %-d")),
                _ => day.format("%A, %b %-d").to_string(),
            };
            let now_or_later = offset >= 0;
            // What has ended today is behind you: the agenda is what's left.
            let events: Vec<&EventVm> = events.into_iter().filter(|e| offset != 0 || e.all_day || e.end.is_none_or(|end| end > now)).collect();
            // Today with nothing left still has its heading, so the list
            // doesn't open on tomorrow as if it were today.
            // The first day is the agenda's own heading.
            let heading = Some(heading);
            if offset == 0 && events.is_empty() {
                items.push(crate::ui::sidebar::AgendaItem {
                    id: String::new(),
                    heading: heading.clone(),
                    when: String::new(),
                    title: "Nothing left today".into(),
                    past: true,
                    now: false,
                    cancelled: false,
                    shared: false,
                    response: "",
                    join: None,
                    join_name: String::new(),
                    conflict: None,
                    in_conflict: false,
                });
            }
            // Meetings that overlap are a group, listed together under a
            // line that says so: by index, the group's heading on its
            // first and whether each is in one.
            let mut conflict_of: Vec<(Option<String>, bool)> = vec![(None, false); events.len()];
            {
                // (A cancelled meeting is at no one's time: no conflict, as on the grid.)
                let span = |e: &EventVm| (!e.all_day && !e.cancelled).then_some(()).and_then(|_| Some((e.start?, e.end?)));
                let mut group: Vec<usize> = Vec::new();
                let mut group_span: Option<(chrono::DateTime<chrono::Local>, chrono::DateTime<chrono::Local>)> = None;
                let mut close = |group: &mut Vec<usize>, span: Option<(chrono::DateTime<chrono::Local>, chrono::DateTime<chrono::Local>)>| {
                    if let (true, Some((from, to))) = (group.len() > 1, span) {
                        let same_half = from.format("%p").to_string() == to.format("%p").to_string();
                        let heading = format!("{} overlapping · {} – {}", group.len(), from.format(if same_half { "%-I:%M" } else { "%-I:%M %p" }), to.format("%-I:%M %p"));
                        for (n, ix) in group.iter().enumerate() {
                            conflict_of[*ix] = ((n == 0).then(|| heading.clone()), true);
                        }
                    }
                    group.clear();
                };
                for (ix, e) in events.iter().enumerate() {
                    let Some((start, end)) = span(e) else { continue };
                    match group_span {
                        Some((from, to)) if start < to => group_span = Some((from, to.max(end))),
                        _ => {
                            close(&mut group, group_span);
                            group_span = Some((start, end));
                        }
                    }
                    group.push(ix);
                }
                close(&mut group, group_span);
            }
            for (ix, e) in events.into_iter().enumerate() {
                let when = match (e.all_day, e.start, e.end) {
                    (true, _, _) => "All day".to_string(),
                    (_, Some(s), Some(en)) => {
                        let same_half = s.format("%p").to_string() == en.format("%p").to_string();
                        format!("{} – {}", s.format(if same_half { "%-I:%M" } else { "%-I:%M %p" }), en.format("%-I:%M %p"))
                    }
                    (_, Some(s), None) => s.format("%-I:%M %p").to_string(),
                    _ => String::new(),
                };
                items.push(crate::ui::sidebar::AgendaItem {
                    id: e.id.clone(),
                    heading: heading.clone().filter(|_| ix == 0),
                    when,
                    title: super::calendar::shown_subject(e).to_string(),
                    past: !now_or_later || (!e.all_day && e.end.is_some_and(|end| end <= now)),
                    now: !e.all_day && !e.cancelled && e.start.is_some_and(|s| s <= now) && e.end.is_some_and(|end| end > now),
                    cancelled: e.cancelled,
                    shared: e.calendar.is_some(),
                    response: match e.response.as_deref() {
                        _ if e.cancelled => "Canceled",
                        Some("Accepted") => "Accepted",
                        Some("TentativelyAccepted") => "Tentative",
                        Some("Declined") => "Declined",
                        Some("Organizer") => "Yours",
                        _ => "Not answered",
                    },
                    join: e.join_url.clone().filter(|_| {
                        let now = super::calendar::cal_now();
                        !e.cancelled && e.start.zip(e.end).is_some_and(|(s, en)| now >= s - chrono::Duration::minutes(5) && now < en)
                    }),
                    join_name: e.subject.clone(),
                    conflict: conflict_of[ix].0.clone(),
                    in_conflict: conflict_of[ix].1,
                });
            }
        }
        items
    }

    /// Open the event with this id, as a click on its card does.
    pub(in crate::ui) fn open_event_by_id(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(e) = self.events.iter().find(|e| e.id == id).cloned() {
            self.open_event(e, cx);
        }
    }

    /// Beside the chat's title: a person's presence, or a group's member
    /// count (opening the member list).
    pub(super) fn render_header_extra(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.view != AppView::Chat {
            return None;
        }
        let t = Theme::current(cx);
        let chat = chat!(self).selected.as_deref().and_then(|id| self.find_chat(id))?;
        // The notes chat is "with" myself: no presence to show there, as the
        // official client has none.
        if chat.user_id.as_deref() == Some(self.my_id.as_str()) {
            return None;
        }
        if let Some(uid) = chat.user_id.as_deref() {
            let availability = self.shown_presence().get(uid).cloned();
            let mri = format!("8:orgid:{uid}");
            let hover_bg = t.overlay;
            // Presence beside the name; the actions at the bar's right
            // edge, labelled, as T3 Code places a header's actions.
            let action = |id: &'static str, glyph: &'static str, label: &'static str| {
                div()
                    .id(id)
                    .a11y_button(label)
                    .h(px(28.))
                    .px(px(9.))
                    .gap(px(6.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(t.text_secondary)
                    .hover(move |d| d.bg(hover_bg).text_color(t.text))
                    .active(|d| d.opacity(0.65))
                    .child(icon(glyph, 15., t.text_secondary))
                    .child(label)
            };
            return Some(
                h_flex()
                    .flex_1()
                    .ml(px(10.))
                    .gap(px(6.))
                    .items_center()
                    // Their presence when the service gives one; nothing in
                    // its place when it doesn't (no "Unknown" as if a state).
                    // Someone typing to you is here, whatever the service
                    // last said: `shown_presence` has them so, here and in
                    // the list.
                    .map(|d| {
                        let label = availability_label(availability.as_deref());
                        if label == "Unknown" {
                            return d;
                        }
                        d.child(presence_dot(availability.as_deref(), 8., &t))
                            .child(div().text_size(px(12.)).font_weight(FontWeight::NORMAL).text_color(t.text_tertiary).child(label))
                    })
                    .child(div().flex_1().min_w(px(12.)))
                    // Call them: a direct audio call, through the pre-join
                    // screen like a meeting.
                    .child(
                        action("dm-call-btn", "phone", "Call")
                            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.start_call(&mri, None, cx);
                            })),
                    )
                    // Add people: a group of the two of us and whoever is
                    // picked, as the official client's 1:1 header offers.
                    .child(
                        action("dm-add-people-btn", "users", "Add people")
                            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener({
                                let conv = chat.id.clone();
                                move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.open_add_people(conv.clone(), window, cx);
                                }
                            })),
                    )
                    .into_any_element(),
            );
        }
        // A channel: its Files tab.
        if let Some(group) = chat.group_id.clone().filter(|_| self.channel_team(&chat.id).is_some()) {
            let open = chat!(self).channel_files.is_some();
            let (channel, name) = (chat.id.clone(), chat.title.clone());
            let hover_bg = t.overlay;
            // The channel's actions at the bar's right edge, as a chat's are.
            return Some(
                h_flex()
                    .id("channel-files-btn")
                    .a11y_toggle("Files", open)
                    .ml_auto()
                    .h(px(28.))
                    .px(px(9.))
                    .gap(px(6.))
                    .items_center()
                    .rounded(px(7.))
                    .cursor_pointer()
                    .when(open, |d| d.bg(t.sidebar_item_background))
                    .hover(move |d| d.bg(hover_bg))
                    .active(|d| d.opacity(0.65))
                    .child(icon("file", 15., t.text_secondary))
                    .child(div().text_size(px(12.5)).font_weight(FontWeight::NORMAL).text_color(t.text_secondary).child("Files"))
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.toggle_channel_files(group.clone(), channel.clone(), name.clone(), cx);
                    }))
                    .into_any_element(),
            );
        }
        if chat.member_ids.len() < 2 {
            return None;
        }
        let count = chat.member_ids.len() + 1;
        let hover_bg = t.overlay;
        // A meeting chat whose call is running: how long it's been on, and
        // a Join button (the pre-join screen, not the call itself).
        let (join, live_status, attending) = match (self.live_meeting(), chat.meeting_join_url.clone()) {
            (Some(live), Some(url)) => {
                let clock = super::calls::live_elapsed(live.started_ms);
                // Who's in it, from the roster peek: the first two faces and
                // the count, as the official header shows.
                let in_call: Vec<&crate::call::CallParticipant> = chat!(self).meeting_roster.iter().filter(|p| p.active).collect();
                let faces: Vec<AnyElement> = in_call
                    .iter()
                    .take(2)
                    .enumerate()
                    .map(|(i, p)| {
                        let id = p.id.strip_prefix("8:orgid:").unwrap_or(&p.id).to_string();
                        div()
                            .when(i > 0, |d| d.ml(px(-8.)))
                            .child(self.avatar_el(&self.shown_name(&p.name), &id, Some(&id), 24., cx))
                            .into_any_element()
                    })
                    .collect();
                // That it is on, and for how long, said beside its name.
                let status = h_flex()
                    .ml(px(10.))
                    .flex_none()
                    .gap(px(6.))
                    .items_center()
                    .text_size(px(12.))
                    .font_weight(FontWeight::NORMAL)
                    .child(div().size(px(7.)).rounded_full().bg(t.success))
                    .child(div().text_color(t.text_secondary).child(format!("Live · {clock}")))
                    .into_any_element();
                // Who is in it: the one count the bar gives while it runs.
                let attending = (!in_call.is_empty()).then(|| (faces, in_call.len()));
                (Some(
                    h_flex()
                        .child(
                            div()
                                .id("join-meeting")
                                .a11y_button("Join")
                                .px(px(12.))
                                .h(px(28.))
                                .rounded(px(7.))
                                .flex()
                                .items_center()
                                .bg(t.accent)
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(gpui::white())
                                .cursor_pointer()
                                .active(|d| d.opacity(0.8))
                                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.start_live_call(&url, cx);
                                }))
                                .child("Join"),
                        ),
                ), Some(status), attending)
            }
            _ => (None, None, None),
        };
        // The meeting this chat belongs to, where the calendar has it.
        // (Its next occurrence, or the one on now; else the last there was.)
        let now = super::calendar::cal_now();
        let details = chat
            .is_meeting()
            .then(|| {
                let mut of_chat: Vec<&EventVm> = self.events.iter().filter(|e| !e.cancelled && e.chat_id.as_deref() == Some(chat.id.as_str())).collect();
                of_chat.sort_by_key(|e| e.start);
                of_chat.iter().find(|e| e.end.is_some_and(|end| end > now)).or(of_chat.last()).map(|e| (*e).clone())
            })
            .flatten();
        // From ten minutes before it starts, the way in is in the header.
        let join = match (join, details.as_ref()) {
            (None, Some(e)) if e.start.zip(e.end).is_some_and(|(start, end)| now >= start - chrono::Duration::minutes(10) && now < end) => e.join_url.clone().map(|url| {
                let subject = e.subject.clone();
                h_flex().child(
                    div()
                        .id("meeting-join-soon")
                        .a11y_button("Join")
                        .flex()
                        .h(px(28.))
                        .px(px(12.))
                        .items_center()
                        .rounded(px(7.))
                        .bg(t.accent)
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(gpui::white())
                        .cursor_pointer()
                        .active(|d| d.opacity(0.8))
                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.start_call(&url, Some(subject.clone()), cx);
                        }))
                        .child("Join"),
                )
            }),
            (join, _) => join,
        };
        // When it next is, beside its name. Not while its call is running:
        // the clock and Join say that it is on, and the bar's room is its
        // name's.
        let live = self.live_meeting().is_some();
        let next = details.as_ref().filter(|e| !live && e.end.is_some_and(|end| end > now)).and_then(|e| e.start).map(|start| {
            if start <= now {
                return "On now".to_string();
            }
            let day = match (start.date_naive() - now.date_naive()).num_days() {
                0 => "today".to_string(),
                1 => "tomorrow".to_string(),
                _ => start.format("%a, %b %-d").to_string(),
            };
            format!("Next: {day}, {}", start.format("%-I:%M %p"))
        });
        Some(
            h_flex()
                .flex_1()
                .gap(px(4.))
                .items_center()
                .children(live_status)
                // (It gives way before the name does.)
                .children(next.map(|when| div().ml(px(8.)).min_w_0().truncate().text_size(px(12.)).font_weight(FontWeight::NORMAL).text_color(t.text_tertiary).child(when)))
                .child(div().flex_1().min_w(px(12.)))
                // A group's call starts where a person's does, first among
                // the bar's actions and through the pre-join screen; a
                // meeting has Join there when it is on or about to be.
                .when(chat.is_group(), |d| {
                    let (thread, name) = (chat.id.clone(), chat.title.clone());
                    d.child(
                        div()
                            .id("group-call-btn")
                            .a11y_button("Call")
                            .h(px(28.))
                            .px(px(9.))
                            .gap(px(6.))
                            .rounded(px(7.))
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::NORMAL)
                            .text_color(t.text_secondary)
                            .hover(move |d| d.bg(hover_bg).text_color(t.text))
                            .active(|d| d.opacity(0.65))
                            .child(icon("phone", 15., t.text_secondary))
                            .child("Call")
                            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.start_call(&thread, Some(name.clone()), cx);
                            })),
                    )
                })
                .children(join)
                // A meeting's chat has the way to its meeting among its
                // actions: what tells it from a group's.
                .children(details.map(|event| {
                    h_flex()
                        .id("meeting-details")
                        .a11y_button("Meeting details")
                        .h(px(28.))
                        .px(px(9.))
                        .gap(px(6.))
                        .items_center()
                        .rounded(px(7.))
                        .cursor_pointer()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::NORMAL)
                        .text_color(t.text_secondary)
                        .hover(move |d| d.bg(hover_bg).text_color(t.text))
                        .active(|d| d.opacity(0.65))
                        .child(icon("calendar", 15., t.text_secondary))
                        .child("Meeting details")
                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.open_event(event.clone(), cx);
                        }))
                }))
                .child(
            h_flex()
                .id("members-count")
                .a11y_button(match &attending {
                    Some((_, n)) => format!("{n} in call"),
                    None => format!("{count} members"),
                })
                .px(px(9.))
                .h(px(28.))
                .gap(px(5.))
                .items_center()
                .rounded(px(6.))
                .cursor_pointer()
                .hover(move |d| d.bg(hover_bg))
                .active(|d| d.opacity(0.65))
                .relative()
                .child(zone_recorder(&chat!(self).members_btn_zone))
                .rounded(px(7.))
                // (While its call runs: the faces of who is in it and
                // their number, in the place of the members' count.)
                .map(|d| {
                    let words = |text: String| div().text_size(px(12.5)).font_weight(FontWeight::NORMAL).text_color(t.text_secondary).child(text);
                    match attending {
                        Some((faces, n)) => d.child(h_flex().items_center().children(faces)).child(words(format!("{n} in call"))),
                        None => d.child(icon("users", 15., t.text_secondary)).child(words(format!("{count} members"))),
                    }
                })
                // The click is the button's: not a titlebar press (which
                // would arm a window move) nor half of a titlebar double
                // click (which would zoom the window).
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|this, e: &gpui::ClickEvent, _, cx| {
                    cx.stop_propagation();
                    // Where the list has room beside the messages the
                    // button opens and closes it there; its menu (adding,
                    // naming, leaving) is behind the list's own button.
                    if this.members_panel_fits() {
                        this.prefs.members_panel = !this.prefs.members_panel;
                        this.prefs.save();
                        this.refresh_presence(cx);
                        cx.notify();
                        return;
                    }
                    // From the button's bottom-left corner, wherever on it
                    // the click landed.
                    chat!(this).members_menu = Some(
                        chat!(this).members_btn_zone
                            .get()
                            .map(|b| gpui::point(b.origin.x, b.origin.y + b.size.height + px(4.)))
                            .unwrap_or_else(|| e.position()),
                    );
                    this.refresh_presence(cx);
                    cx.notify();
                })),
                )
                .into_any_element(),
        )
    }

    /// The width of the members panel beside a group's messages.
    const MEMBERS_PANEL_W: f32 = 240.;

    /// Whether the main chat is one whose members can be listed beside it
    /// (a group or a meeting's chat, in the chat view, with no thread open
    /// in that place) in a window with room for the list and a usable
    /// transcript.
    pub(super) fn members_panel_fits(&self) -> bool {
        let main = self.chat_at(Pane::Main);
        let listed = main.selected.as_deref().and_then(|id| self.find_chat(id)).is_some_and(|c| c.member_ids.len() >= 2);
        listed && main.open_thread.is_none() && self.chat_area_w - Self::MEMBERS_PANEL_W >= Self::MAIN_BESIDE_THREAD_MIN_W
    }

    /// The members panel is drawn: asked for, and there is room for it.
    pub(super) fn members_panel_shown(&self) -> bool {
        self.prefs.members_panel && self.members_panel_fits()
    }

    /// The open group's members down the window's far edge, as a chat
    /// server lists them: who is around first, then who is not, each with
    /// their face and presence, and a person's card under the pointer. It
    /// only shows; changing the group is in the members menu, behind the
    /// button at its head.
    pub(super) fn render_members_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        use crate::ui::sidebar::{spaced_caps, GUTTER, SECTION_TEXT, TEXT_EDGE};
        let t = Theme::current(cx);
        let look = self.look();
        let chat = self.chat_at(Pane::Main).selected.as_deref().and_then(|id| self.find_chat(id));
        let mut people: Vec<(String, String, Option<String>)> = Vec::new();
        for id in chat.map(|c| c.member_ids.as_slice()).unwrap_or_default() {
            let name = self.names.get(id).cloned().unwrap_or_else(|| "Unknown".into());
            people.push((id.clone(), name, self.presence_by_id.get(id).cloned()));
        }
        people.sort_by_key(|p| p.1.to_lowercase());
        people.insert(0, (self.my_id.clone(), self.my_name.clone(), self.my_presence.as_ref().and_then(|p| p.shown_availability())));
        let around = |availability: &Option<String>| !matches!(availability.as_deref(), None | Some("Offline") | Some("PresenceUnknown"));
        let (here, away): (Vec<_>, Vec<_>) = people.into_iter().partition(|p| around(&p.2));
        let heading = |label: &str, n: usize| {
            div()
                // (As far over its first row as a sidebar's section name.)
                .h(px(36.))
                .px(px(TEXT_EDGE))
                .pt(px(8.))
                .pb(px(4.))
                .flex()
                .items_center()
                .text_size(px(SECTION_TEXT))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.sidebar_text_muted)
                .child(format!("{}  \u{b7}  {n}", spaced_caps(label)))
        };
        let hover_bg = t.sidebar_row_hover;
        let row = |(id, name, availability): (String, String, Option<String>), cx: &mut Context<Self>| {
            let present = around(&availability);
            let status = Some(availability_label(availability.as_deref())).filter(|l| present && *l != "Available" && *l != "Unknown");
            let (uid, card_name, me) = (id.clone(), name.clone(), id == self.my_id);
            div().px(px(GUTTER)).py(px(1.)).child(
                h_flex()
                    .id(SharedString::from(format!("person-anchor-panel-{id}")))
                    .h(px(42.))
                    .px(px(8.))
                    .gap(px(10.))
                    .items_center()
                    .rounded(px(crate::theme::corner::ROW))
                    .hover(move |d| d.bg(hover_bg))
                    .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                        this.person_anchor_hover(&uid, &card_name, *hovered, window.mouse_position(), cx);
                    }))
                    .child(
                        div()
                            .relative()
                            .flex_none()
                            .when(!present, |d| d.opacity(0.55))
                            .child(look.avatar_el(&look.shown_name(&name), &id, Some(&id), 32.))
                            .child(presence_badge(availability.as_deref(), 11., t.sidebar, &t).absolute().right(px(-1.)).bottom(px(-1.))),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(1.))
                            .child(
                                h_flex()
                                    .min_w_0()
                                    .gap(px(6.))
                                    .items_center()
                                    .child(div().min_w_0().map(|d| look.name_clip(d)).text_size(px(13.5)).text_color(if present { t.sidebar_text } else { t.text_tertiary }).child(look.name_el(&name)))
                                    .when(me, |d| d.child(div().flex_none().text_size(px(11.5)).text_color(t.text_tertiary).child("you"))),
                            )
                            .children(status.map(|label| div().truncate().text_size(px(11.5)).text_color(t.text_tertiary).child(label))),
                    ),
            )
        };
        let mut list = v_flex().id("members-panel-list").a11y_list("Members").flex_1().min_h_0().overflow_y_scroll().pb(px(16.));
        if !here.is_empty() {
            list = list.child(heading("Online", here.len()));
            for p in here {
                list = list.child(row(p, cx));
            }
        }
        if !away.is_empty() {
            list = list.child(heading("Offline", away.len()));
            for p in away {
                list = list.child(row(p, cx));
            }
        }
        let menu_hover = t.overlay;
        v_flex()
            .w(px(Self::MEMBERS_PANEL_W))
            .flex_none()
            .h_full()
            .relative()
            .bg(t.sidebar)
            .border_l_1()
            .border_color(t.sidebar_border)
            .child(list)
            // The way to the members menu: add people, name the group, leave.
            .child(
                div()
                    .id("members-panel-menu")
                    .a11y_button("Manage members")
                    .absolute()
                    .top(px(8.))
                    // (Its glyph as far from the panel's edge as the names
                    // are from its other one.)
                    .right(px(12.))
                    .size(px(26.))
                    .rounded(px(crate::theme::corner::SMALL))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(move |d| d.bg(menu_hover))
                    .tooltip(|window, cx| gpui_component::tooltip::Tooltip::new("Manage members").build(window, cx))
                    .child(icon("more-horizontal", 15., t.text_secondary))
                    .on_click(cx.listener(|this, e: &gpui::ClickEvent, _, cx| {
                        cx.stop_propagation();
                        chat!(this).members_menu = Some(e.position() - gpui::point(px(220.), px(0.)));
                        this.refresh_presence(cx);
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    /// The open group's members with their presence.
    pub(super) fn render_members_menu(&self, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::current(cx);
        let chat = chat!(self).selected.as_deref().and_then(|id| self.find_chat(id));
        let mut people: Vec<(String, String)> = vec![(self.my_id.clone(), format!("{} (you)", self.my_name))];
        if let Some(chat) = chat {
            for id in &chat.member_ids {
                let name = self.names.get(id).cloned().unwrap_or_else(|| "Unknown".into());
                people.push((id.clone(), name));
            }
        }
        people[1..].sort_by_key(|a| a.1.to_lowercase());
        let mut list = menu::panel(&t).min_w(px(240.)).max_h(px(420.));
        list = list.child(menu::heading(&t, format!("{} members", people.len())));
        // A group (not a 1:1, not a meeting chat) can be changed here; a
        // 1:1 with someone else can have people added, which makes a group
        // of everyone (see `add_member`).
        let group = chat.filter(|c| c.is_group()).map(|c| c.id.clone());
        let direct = chat.filter(|c| c.user_id.as_deref().is_some_and(|u| u != self.my_id)).map(|c| c.id.clone());
        let hover_bg = t.overlay;
        let mut rows = v_flex().id("members-list").gap(px(1.)).overflow_y_scroll().max_h(px(370.));
        for (id, name) in people {
            let availability = if id == self.my_id {
                self.my_presence.as_ref().and_then(|p| p.shown_availability())
            } else {
                self.presence_by_id.get(&id).cloned()
            };
            let removable = group.is_some() && id != self.my_id;
            let hovered = chat!(self).member_hovered.as_deref() == Some(id.as_str());
            let (hover_id, remove_id, conv) = (id.clone(), id.clone(), group.clone().unwrap_or_default());
            rows = rows.child(
                h_flex()
                    .id(SharedString::from(format!("member-{id}")))
                    .a11y_row(self.shown_name(&name), false)
                    .gap(px(8.))
                    .items_center()
                    .px(px(10.))
                    .py(px(4.))
                    .rounded(px(6.))
                    .when(removable, |d| {
                        d.on_hover(cx.listener(move |this, h: &bool, _, cx| {
                            let now = if *h { Some(hover_id.clone()) } else { None };
                            if chat!(this).member_hovered != now && (*h || chat!(this).member_hovered.as_deref() == Some(hover_id.as_str())) {
                                chat!(this).member_hovered = now;
                                cx.notify();
                            }
                        }))
                    })
                    .child(self.look().avatar_el(&self.shown_name(&name), &id, Some(&id), 22.))
                    .child(div().flex_1().min_w_0().map(|d| self.name_clip(d)).text_size(px(13.)).child(self.name_el(&name)))
                    .child(presence_dot(availability.as_deref(), 8., &t))
                    .when(removable && hovered, |d| {
                        d.child(
                            div()
                                .id(SharedString::from(format!("member-remove-{id}")))
                                .a11y_button(format!("Remove {}", self.shown_name(&name)))
                                .size(px(20.))
                                .rounded(px(5.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(move |d| d.bg(hover_bg))
                                .child(icon("x", 11., t.text_secondary))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.remove_member(conv.clone(), remove_id.clone(), cx);
                                })),
                        )
                    }),
            );
        }
        list = list.child(rows);
        if let Some(conv) = direct {
            list = list.child(menu::separator(&t)).child(menu::icon_row(&t, "members-add", "users", "Add people").on_click(cx.listener(
                move |this, _, window, cx| this.open_add_people(conv.clone(), window, cx),
            )));
        }
        if let Some(conv) = group {
            let action = |id: &'static str, glyph: &'static str, label: String| menu::icon_row(&t, id, glyph, label);
            let leave_label = if chat!(self).leave_armed { "Leave the chat? Click again".to_string() } else { "Leave".to_string() };
            list = list
                .child(menu::separator(&t))
                .child(action("members-add", "users", "Add people".into()).on_click(cx.listener({
                    let conv = conv.clone();
                    move |this, _, window, cx| this.open_add_people(conv.clone(), window, cx)
                })))
                .child(action("members-rename", "pencil", "Name the group".into()).on_click(cx.listener({
                    let conv = conv.clone();
                    move |this, _, window, cx| this.open_rename_dialog(conv.clone(), window, cx)
                })))
                .child(action("members-leave", "x", leave_label).on_click(cx.listener({
                    let conv = conv.clone();
                    move |this, _, _, cx| {
                        if chat!(this).leave_armed {
                            let me = this.my_id.clone();
                            this.remove_member(conv.clone(), me, cx);
                        } else {
                            chat!(this).leave_armed = true;
                            cx.notify();
                        }
                    }
                })));
        }
        overlay::Overlay::popover("members-menu", pos + gpui::point(px(0.), px(12.)), 60).render(
            list.child(self.pane_scope(self.pane, cx)).on_mouse_move(cx.listener(|_, _, _, cx| cx.notify())).into_any_element(),
            overlay::Layer::MembersMenu,
            cx,
        )
    }

    /// The status toast over the transcript: a line of text that dismisses
    /// itself, with Retry when it's about a send that failed. `above` is
    /// what floats over the bottom of where it is drawn (a chat's
    /// composer), which it sits clear of. A failed request, and words too
    /// long to take in at a glance, stay longer and have a button that
    /// copies them.
    pub(super) fn render_toast(&mut self, above: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let status = self.status.clone()?;
        // A failed request is said as what failed, why, and the service's
        // codes; its words whole (the service's answer, for whoever
        // looks into it) are what the button copies.
        let failure = teams_model::failure::Failure::read(&status);
        let long = failure.is_some() || status.chars().count() > 80;
        let shown_for = Duration::from_secs(if long { 30 } else { 8 });
        match &self.status_shown {
            Some((shown, at)) if *shown == status => {
                if at.elapsed() > shown_for && chat!(self).failed_send.is_none() && self.downloads_active == 0 {
                    self.status = None;
                    self.status_shown = None;
                    return None;
                }
            }
            _ => {
                self.status_shown = Some((status.clone(), std::time::Instant::now()));
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(shown_for + Duration::from_millis(50)).await;
                    let _ = this.update(cx, |_, cx| cx.notify());
                })
                .detach();
            }
        }
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        let retry = chat!(self).failed_send.is_some();
        // (A calendar move's own toast offers to take it back.)
        let undo = self.cal_undo.as_ref().is_some_and(|change| change.said == status);
        let redo = self.cal_redo.as_ref().is_some_and(|change| change.said == status);
        let toast = h_flex()
            .id("toast")
            .on_click(|_, _, cx| cx.stop_propagation())
            .gap(px(10.))
            .items_center()
            .px(px(12.))
            .py(px(7.))
            .rounded(px(9.))
            .map(|d| t.glass(d))
            .text_size(px(12.5))
            .text_color(t.text)
            // (A second line, where the words have one, is the reason:
            // quieter, under what happened.)
            .child(match &failure {
                Some(failure) => v_flex()
                    .max_w(px(420.))
                    .gap(px(2.))
                    .child(div().font_weight(FontWeight::MEDIUM).child(failure.what.clone()))
                    .children(failure.reason.clone().map(|reason| div().text_size(px(12.)).line_height(px(17.)).text_color(t.text_secondary).child(reason)))
                    .child(div().text_size(px(11.)).line_height(px(15.)).text_color(t.text_tertiary).child(failure.codes.clone())),
                None => {
                    let (head, reason) = status.split_once('\n').map_or((status.as_str(), None), |(head, reason)| (head, Some(reason)));
                    v_flex().max_w(px(520.)).gap(px(2.)).child(head.to_string()).children(reason.map(|reason| div().text_size(px(11.5)).line_height(px(16.)).text_color(t.text_tertiary).child(reason.to_string())))
                }
            })
            .when(retry, |d| {
                d.child(
                    div()
                        .id("toast-retry")
                        .a11y_button("Retry")
                        .px(px(8.))
                        .py(px(2.))
                        .rounded(px(6.))
                        .text_color(t.link())
                        .cursor_pointer()
                        .hover(move |d| d.bg(hover_bg))
                        .active(|d| d.opacity(0.65))
                        .child("Retry")
                        .on_click(cx.listener(|this, _, _, cx| this.retry_failed_send(cx))),
                )
            })
            .when(undo, |d| {
                d.child(
                    div()
                        .id("toast-undo")
                        .a11y_button("Undo")
                        .px(px(8.))
                        .py(px(2.))
                        .rounded(px(6.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.link())
                        .cursor_pointer()
                        .hover(move |d| d.bg(hover_bg))
                        .active(|d| d.opacity(0.65))
                        .child("Undo")
                        .on_click(cx.listener(|this, _, _, cx| this.cal_undo_last(false, cx))),
                )
            })
            .when(redo, |d| {
                d.child(
                    div()
                        .id("toast-redo")
                        .a11y_button("Redo")
                        .px(px(8.))
                        .py(px(2.))
                        .rounded(px(6.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.link())
                        .cursor_pointer()
                        .hover(move |d| d.bg(hover_bg))
                        .active(|d| d.opacity(0.65))
                        .child("Redo")
                        .on_click(cx.listener(|this, _, _, cx| this.cal_undo_last(true, cx))),
                )
            })
            .when(long, |d| {
                let copied = self.status_copied.as_deref() == Some(status.as_str());
                let words = status.clone();
                d.child(
                    div()
                        .id("toast-copy")
                        .a11y_button("Copy")
                        .flex_none()
                        .p(px(2.))
                        .rounded(px(4.))
                        .cursor_pointer()
                        .hover(move |d| d.bg(hover_bg))
                        .tooltip(|window, cx| gpui_component::tooltip::Tooltip::new("Copy").build(window, cx))
                        .child(if copied { icon("check", 12., t.success) } else { icon("copy", 12., t.text_tertiary) })
                        .on_click(cx.listener(move |this, _, _, cx| this.copy_status(words.clone(), cx))),
                )
            })
            .child(
                div()
                    .id("toast-close")
                    .a11y_button("Dismiss")
                    .p(px(2.))
                    .rounded(px(4.))
                    .cursor_pointer()
                    .hover(move |d| d.bg(hover_bg))
                    .child(icon("x", 12., t.text_tertiary))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.status = None;
                        this.status_shown = None;
                        if chat!(this).failed_send.take().is_some() {
                            // Giving up on it: the placeholder goes too.
                            chat!(this).messages.retain(|m| !m.pending);
                        }
                        cx.notify();
                    })),
            );
        Some(
            div()
                .absolute()
                .bottom(px(above + 12.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(crate::ui::motion::pop_in(SharedString::from(format!("toast-{}", self.status_shown.as_ref().map(|(_, at)| at.elapsed().as_secs()).unwrap_or(0) / 100)), toast, 0., 6.))
                .into_any_element(),
        )
    }

    /// Copy the toast's words to the clipboard, and show them copied for a
    /// moment.
    fn copy_status(&mut self, words: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(words.clone()));
        self.status_copied = Some(words);
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(1500)).await;
            let _ = this.update(cx, |this, cx| {
                this.status_copied = None;
                cx.notify();
            });
        })
        .detach();
    }

    /// Alt+Up / Alt+Down: the previous or next conversation in the sidebar.
    pub(super) fn select_adjacent_conversation(&mut self, next: bool, cx: &mut Context<Self>) {
        let convs: Vec<(String, String)> = self
            .sidebar_rows()
            .into_iter()
            .filter_map(|row| match row {
                SideRow::Conv(c) | SideRow::Channel(c) => Some((c.id, c.title)),
                _ => None,
            })
            .collect();
        if convs.is_empty() {
            return;
        }
        let current = chat!(self).selected.as_deref().and_then(|id| convs.iter().position(|(cid, _)| cid == id));
        let target = match (current, next) {
            (Some(i), true) => (i + 1).min(convs.len() - 1),
            (Some(i), false) => i.saturating_sub(1),
            (None, _) => 0,
        };
        let (id, title) = convs[target].clone();
        self.select_conversation(id, title, cx);
    }

    /// Main-pane top bar: current title on the left, actions on the right.
    pub(super) fn render_topbar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::current(cx);
        let title: AnyElement = match self.view {
            // The days shown, and the way to a month to pick another from.
            AppView::Calendar => h_flex()
                .id("cal-title")
                .a11y_button(self.cal_title())
                .flex_none()
                .gap(px(6.))
                .items_center()
                .cursor_pointer()
                // (Beside the sidebar the bar is short of room: this year's
                // dates go without their year, and there is no chevron.)
                .child({
                    let title = self.cal_title();
                    let year = chrono::Local::now().format("%Y").to_string();
                    match title.strip_suffix(&format!(", {year}")).or_else(|| title.strip_suffix(&format!(" {year}"))) {
                        Some(short) if self.chat_area_w < 860. => short.to_string(),
                        _ => title,
                    }
                })
                .when(self.chat_area_w >= 860., |d| d.child(icon("chevron-down", 14., t.text_tertiary)))
                .on_click(cx.listener(|this, _, _, cx| this.toggle_calendar_agenda(cx)))
                .into_any_element(),
            AppView::Activity => "All activity".into_any_element(),
            AppView::Recordings => "Recordings".into_any_element(),
            AppView::Chat => match chat!(self).selected.as_deref().and_then(|id| self.find_chat(id)) {
                Some(chat) if chat.title == chat!(self).selected_title => self.chat_title_el(chat),
                _ => chat!(self).selected_title.clone().into_any_element(),
            },
        };
        // A channel names its team before it, as the official client's
        // header does, so a channel doesn't read as one more group chat.
        let team = (self.view == AppView::Chat)
            .then(|| chat!(self).selected.as_deref())
            .flatten()
            .and_then(|id| self.teams.iter().find(|team| team.channels.iter().any(|c| c.id == id)))
            .map(|team| team.name.clone());
        let title: AnyElement = match team {
            Some(team) => h_flex()
                .min_w_0()
                .gap(px(8.))
                .items_center()
                .child(div().flex_none().text_color(t.text_secondary).font_weight(FontWeight::NORMAL).child(team))
                .child(div().flex_none().text_color(t.text_tertiary).font_weight(FontWeight::NORMAL).child("/"))
                .child(div().min_w_0().child(title))
                .into_any_element(),
            // A chat is headed by its picture: the person's, or the
            // group's faces, as its row in the list has.
            None => match (self.view == AppView::Chat).then(|| chat!(self).selected.as_deref().and_then(|id| self.find_chat(id))).flatten() {
                Some(chat) => h_flex().min_w_0().gap(px(9.)).items_center().child(self.look().chat_avatar_el(chat, 24.)).child(div().min_w_0().child(title)).into_any_element(),
                None => title,
            },
        };
        // (The calendar's bar beside the sidebar is short of room: its
        // parts sit closer.)
        let tight = self.view == AppView::Calendar && self.chat_area_w < 860.;
        h_flex()
            .id("topbar")
            .a11y_toolbar("Top bar")
            .h(px(44.))
            // (Its leading glyph at the gutter of what is under it.)
            .pl(px(if tight { 12. } else { 21. }))
            .pr(px(if tight { 12. } else { 16. }))
            .items_center()
            .gap(px(if tight { 4. } else { 8. }))
            .border_b_1()
            .border_color(t.border)
            // The sidebar's switch leads the bar, where it stays while the
            // sidebar is put away.
            .child({
                let tip = if self.sidebar_collapsed { "Show sidebar" } else { "Hide sidebar" };
                div()
                    .id("toggle-sidebar")
                    .a11y_button(tip)
                    .size(px(26.))
                    .ml(px(-5.))
                    .flex_none()
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|d| d.bg(t.overlay))
                    .active(|d| d.opacity(0.7))
                    .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(tip).build(window, cx))
                    .child(Icon::new(IconName::PanelLeft).size(px(15.)).text_color(t.text_secondary))
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.toggle_chat_list(cx);
                    }))
            })
            // The calendar's date controls lead, ahead of the title, so a
            // title of another width never moves them under the pointer.
            .when(self.view == AppView::Calendar, |bar| {
                let arrow = |id: &'static str, icon: IconName| {
                    div()
                        .id(id)
                        .size(px(26.))
                        .rounded(px(6.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|d| d.bg(t.overlay))
                        .child(Icon::new(icon).size(px(16.)).text_color(t.text_secondary))
                };
                bar.child(
                    div()
                        .id("cal-today")
                        .a11y_button("Today")
                        .px(px(10.))
                        .h(px(26.))
                        .rounded(px(7.))
                        .flex()
                        .items_center()
                        .text_size(px(12.5))
                        .text_color(t.text_secondary)
                        .border_1()
                        .border_color(t.border)
                        .cursor_pointer()
                        .hover(|d| d.bg(t.sidebar_item_background).text_color(t.text))
                        .child("Today")
                        .on_click(cx.listener(|this, _, _, cx| this.cal_go_to(chrono::Local::now().date_naive(), cx))),
                )
                .child(arrow("cal-prev", IconName::ChevronLeft).a11y_button("Earlier").on_click(cx.listener(|this, _, _, cx| this.cal_shift(false, cx))))
                .child(arrow("cal-next", IconName::ChevronRight).a11y_button("Later").on_click(cx.listener(|this, _, _, cx| this.cal_shift(true, cx))))
            })
            .child(
                div()
                    .id("topbar-drag")
                    .flex_1()
                    .min_w_0()
                    // The calendar's title keeps its width; the space
                    // after it moves the window.
                    .when(self.view == AppView::Calendar, |d| d.flex_none())
                    .h_full()
                    .flex()
                    .items_center()
                    .map(|d| self.name_clip(d))
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.text)
                    .on_double_click(cx.listener(|_, _, window, cx| {
                        if cfg!(target_os = "macos") {
                            window.titlebar_double_click();
                        } else {
                            window.zoom_window();
                        }
                        cx.notify();
                    }))
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, _, _, _| this.titlebar_move_armed = true),
                    )
                    .on_mouse_up(
                        gpui::MouseButton::Left,
                        cx.listener(|this, _, _, _| this.titlebar_move_armed = false),
                    )
                    .on_mouse_move(cx.listener(|this, _, window, cx| {
                        if this.titlebar_move_armed {
                            this.titlebar_move_armed = false;
                            Self::begin_window_move(window, cx);
                        }
                    }))
                    .child(title)
                    .children(self.render_header_extra(cx))
                    .when(self.view == AppView::Chat && crate::ui::motion::past_delay(chat!(self).loading_messages_since), |d| {
                        d.child(div().ml(px(10.)).child(crate::ui::motion::spinner("header-loading", 14., t.text_tertiary)))
                    }),
            )
            // Mark all read, at the bar's end over the feed.
            .when(self.view == AppView::Activity, |bar| bar.child(div().flex_1()).children(self.render_mark_all_read(cx)))
            // List or grid, at the bar's end over the recordings.
            .when(self.view == AppView::Recordings && self.recorded.open.is_none(), |bar| bar.child(div().flex_1()).child(self.render_recordings_layout_switch(cx)))
            .when(self.view == AppView::Calendar, |bar| {
                // The space between the dates and the views moves the
                // window; the views and New sit at the right, as the
                // official client and Google's have them.
                bar.child(
                    div()
                        .id("topbar-drag-rest")
                        .flex_1()
                        .h_full()
                        .on_double_click(cx.listener(|_, _, window, cx| {
                            if cfg!(target_os = "macos") {
                                window.titlebar_double_click();
                            } else {
                                window.zoom_window();
                            }
                            cx.notify();
                        }))
                        .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, _| this.titlebar_move_armed = true))
                        .on_mouse_up(gpui::MouseButton::Left, cx.listener(|this, _, _, _| this.titlebar_move_armed = false))
                        .on_mouse_move(cx.listener(|this, _, window, cx| {
                            if this.titlebar_move_armed {
                                this.titlebar_move_armed = false;
                                Self::begin_window_move(window, cx);
                            }
                        })),
                )
                .child({
                    // The views as one segmented control, the one shown
                    // raised in it.
                    let mut views = h_flex().p(px(2.)).gap(px(2.)).rounded(px(8.)).bg(t.overlay);
                    for (id, label, view, tip) in [
                        ("cal-d", "Day", CalView::Day, "Day (D)"),
                        ("cal-3", "3 days", CalView::ThreeDays, "3 days (3)"),
                        ("cal-ww", "Work week", CalView::WorkWeek, "Work week (X)"),
                        ("cal-w", "Week", CalView::Week, "Week (W)"),
                        ("cal-m", "Month", CalView::Month, "Month (M)"),
                    ] {
                        // (Beside the sidebar the bar has no room for a
                        // fifth: three days is its key's and the menu's
                        // there, and has its button while it is on, the
                        // other four staying where they are.)
                        if view == CalView::ThreeDays && self.chat_area_w < 860. && self.cal_view != CalView::ThreeDays {
                            continue;
                        }
                        let on = self.cal_view == view;
                        views = views.child(
                            div()
                                .id(id)
                                .a11y_toggle(label, on)
                                .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(tip).build(window, cx))
                                .px(px(if self.chat_area_w < 860. { 6. } else { 9. }))
                                .h(px(22.))
                                .rounded(px(6.))
                                .flex()
                                .items_center()
                                .text_size(px(12.))
                                .cursor_pointer()
                                .when(on, |d| crate::ui::look::lit_segment(d, &t).text_color(t.text))
                                .when(!on, |d| d.text_color(t.text_secondary).hover(|d| d.text_color(t.text)))
                                .child(label)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if this.cal_view == view {
                                        return;
                                    }
                                    this.cal_view = view;
                                    this.load_calendar(cx);
                                    if view != CalView::Month {
                                        this.scroll_cal_to_morning(cx);
                                    }
                                    cx.notify();
                                })),
                        );
                    }
                    views
                })
                .when(self.chat_area_w >= 860., |d| d.child(div().w(px(8.))))
                // What needs settling in the days shown, apart from the way
                // to the agenda: it opens the list, where each conflict is
                // grouped.
                .children(Some(self.cal_conflicts()).filter(|n| *n > 0 && self.chat_area_w >= 860.).map(|n| {
                    div()
                        .id("cal-conflicts")
                        .a11y_button(if n == 1 { "1 conflict".to_string() } else { format!("{n} conflicts") })
                        .px(px(9.))
                        .h(px(26.))
                        .rounded(px(7.))
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .text_size(px(12.5))
                        .text_color(t.warning)
                        .cursor_pointer()
                        .hover(|d| d.bg(t.warning.opacity(0.12)))
                        .tooltip(|window, cx| gpui_component::tooltip::Tooltip::new("Meetings that share a time: see them in the agenda").build(window, cx))
                        .child(Icon::new(IconName::Info).size(px(13.)).text_color(t.warning))
                        // (Beside the sidebar the bar is short of room: the number alone.)
                        .child(if self.chat_area_w < 860. { n.to_string() } else if n == 1 { "1 conflict".to_string() } else { format!("{n} conflicts") })
                        .on_click(cx.listener(|this, _, _, cx| {
                            if !this.prefs.calendar_agenda_open {
                                this.toggle_calendar_agenda(cx);
                            }
                        }))
                }))
                // The field that finds a meeting or goes to a date.
                .child(
                    div()
                        .id("cal-find-btn")
                        .a11y_button("Find a meeting or go to a date")
                        .px(px(7.))
                        .h(px(26.))
                        .rounded(px(7.))
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .hover(|d| d.bg(t.sidebar_item_background))
                        .tooltip(|window, cx| gpui_component::tooltip::Tooltip::new("Find a meeting or go to a date (G)").build(window, cx))
                        .child(Icon::new(IconName::Search).size(px(14.)).text_color(t.text_secondary))
                        .on_click(cx.listener(|this, _, window, cx| this.open_cal_find(window, cx))),
                )
                // The days' meetings as a list, for a crowded day.
                .child({
                    let open = self.prefs.calendar_agenda_open;
                    // (In words where the bar has the room for them.)
                    let roomy = self.chat_area_w >= 860.;
                    let conflicts = self.cal_conflicts();
                    div()
                        .id("cal-agenda")
                        .a11y_toggle("Agenda", open)
                        .px(px(9.))
                        .h(px(26.))
                        .rounded(px(7.))
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .text_size(px(12.5))
                        .text_color(if open { t.text } else { t.text_secondary })
                        .cursor_pointer()
                        .when(open, |d| d.bg(t.sidebar_item_background))
                        .hover(|d| d.bg(t.sidebar_item_background).text_color(t.text))
                        .tooltip(move |window, cx| {
                            gpui_component::tooltip::Tooltip::new(match (open, conflicts) {
                                (true, _) => "Hide agenda (A)".to_string(),
                                (false, 0) => "Show agenda (A)".to_string(),
                                (false, 1) => "Open agenda (A) · 1 scheduling conflict".to_string(),
                                (false, n) => format!("Open agenda (A) · {n} scheduling conflicts"),
                            })
                            .build(window, cx)
                        })
                        .child(icon("layout-list", 13., t.text_secondary))
                        .when(roomy, |d| d.child("Agenda"))
                        // (Beside the sidebar, the conflicts it lists are counted on it.)
                        .when(!roomy && conflicts > 0, |d| {
                            d.child(div().text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.warning).child(if conflicts == 1 { "1 conflict".to_string() } else { format!("{conflicts} conflicts") }))
                        })
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_calendar_agenda(cx)))
                })
                .child(
                    div()
                        .id("cal-new")
                        .a11y_button("New event")
                        .pl(px(7.))
                        .pr(px(10.))
                        .h(px(26.))
                        .rounded(px(7.))
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .text_size(px(12.5))
                        .text_color(t.text_secondary)
                        .cursor_pointer()
                        .hover(|d| d.bg(t.sidebar_item_background).text_color(t.text))
                        .tooltip(|window, cx| gpui_component::tooltip::Tooltip::new("New event (C)").build(window, cx))
                        .child(icon("plus", 13., t.text_secondary))
                        // Its word wherever the bar has the room: beside
                        // the sidebar that is unless a conflict's count or
                        // a long title is using it. (Widths by the letters:
                        // the bar's fixed parts, its title, the count, the
                        // word; then the window's own buttons.)
                        .when(
                            self.chat_area_w >= 860. || {
                                // (As the bar writes it there: this year's without its year.)
                                let title = self.cal_title();
                                let year = chrono::Local::now().format("%Y").to_string();
                                let title = title.strip_suffix(&format!(", {year}")).or_else(|| title.strip_suffix(&format!(" {year}"))).unwrap_or(&title);
                                let conflict = if self.cal_conflicts() > 0 { 66. } else { 0. } + if self.cal_view == CalView::ThreeDays { 56. } else { 0. };
                                480. + super::calendar::line_px(title) * 1.6 + conflict + 34. <= self.chat_area_w - 111.
                            },
                            |d| d.child("New"),
                        )
                        .on_click(cx.listener(|this, _, window, cx| this.open_new_event(window, cx))),
                )
                // (Always there: its menu holds the views and the sheet
                // of keys as well as the calendars.)
                .map(|d| {
                    d.child(
                        div()
                            .id("cal-list")
                            .a11y_button("Views, calendars and shortcuts")
                            .size(px(26.))
                            .rounded(px(7.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .when(self.calendars_menu.is_some(), |d| d.bg(t.sidebar_item_background))
                            .hover(|d| d.bg(t.sidebar_item_background))
                            .tooltip(|window, cx| gpui_component::tooltip::Tooltip::new("Views, calendars and shortcuts").build(window, cx))
                            .child(icon("sliders", 14., t.text_secondary))
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(|this, e: &gpui::MouseDownEvent, _, cx| {
                                    this.calendars_menu = Some(e.position);
                                    cx.notify();
                                }),
                            ),
                    )
                })
                // (The agenda pane is shown and put away from the rail's
                // first button, as the list of conversations is.)
            })
            // The window's own controls set apart from the view's.
            .when(!cfg!(target_os = "macos"), |d| d.child(div().flex_none().w(px(1.)).h(px(16.)).mx(px(10.)).bg(t.border)))
            .child(window_controls(window, cx))
    }
}

