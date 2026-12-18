//! The call's stage, as the GPUI app's `render_call_overlay` and
//! `call_tile` draw it: a tile per person in the call (us first), in rows
//! of teams-model's [`TileLayout`] columns, centred; each a rounded card
//! with their video, or their face and name, their name in a pill over the
//! video, a mark while their microphone is off, ringed in the accent while
//! they talk (a `Live` the call's tick sets, so talking never runs the
//! view). With a screen shared (someone else's, or ours as sent) the
//! screen takes the stage, letterboxed (`teams_model::call::share_stage`
//! and `letterbox`), the wheel or a pinch zooming about the pointer, a
//! drag panning and a double click toggling the fit and twice it, and the
//! tiles go to a strip of small ones under it. The tiles narrow to fit
//! the stage beside the side panel, and a strip that still can't fit
//! scrolls sideways, a mouse wheel's turn too.

use rune::{Color, Cursor, Drag, El, Live, Phase, ScrollPos, SurfaceFit, Tx, WheelEvent, col, el, icon, row, text};
use teams_model::call::{TILE_GAP, TileLayout, letterbox, share_stage, stage_w};

use crate::call::video::{Board, LOCAL_PREVIEW, LOCAL_SHARE, REMOTE_SHARE, SlotVideo};
use crate::call::{ActiveCall, ME};
use crate::icons;
use crate::look::{self, Look};
use crate::media::Pic;
use crate::state::Teams;

/// One person on the stage.
pub struct Tile<'a> {
    pub name: String,
    /// Their participant id (or a stand-in), for the avatar's hue and the
    /// tile's key.
    pub id: String,
    /// Their user object id, for the avatar's picture.
    pub user_id: Option<String>,
    pub is_me: bool,
    pub muted: bool,
    pub ring: Option<&'a Live<f32>>,
    pub video: Option<&'a SlotVideo>,
}

/// The tiles of `call`, us first: our own tile while the roster doesn't
/// have us yet, then everyone active.
pub fn tiles<'a>(s: &Teams, call: &'a ActiveCall, board: &'a Board) -> Vec<Tile<'a>> {
    let mut people: Vec<_> = call.roster.iter().filter(|p| p.active).collect();
    people.sort_by_key(|p| !call.is_me(p));
    let mut out = Vec::new();
    if !people.iter().any(|p| call.is_me(p)) {
        out.push(Tile {
            name: s.m.read().me.name.clone(),
            id: s.m.read().me.id.clone(),
            user_id: Some(s.m.read().me.id.clone()),
            is_me: true,
            muted: call.muted,
            ring: call.rings.get(ME),
            video: board.slots.get(&LOCAL_PREVIEW),
        });
    }
    for p in people {
        let is_me = call.is_me(p);
        // Remote video sits on the slot subscribed for them; our own tile
        // shows the local preview, or our other device's camera when it's
        // the one sending.
        let slot = p.video_slot.and_then(|slot| board.slots.get(&slot));
        let video = if is_me { board.slots.get(&LOCAL_PREVIEW).or(slot) } else { slot };
        out.push(Tile {
            name: p.name.clone(),
            id: p.id.clone(),
            user_id: p.user_id().map(str::to_owned),
            is_me,
            // Our mute is what we set; theirs is what the roster reports.
            muted: if is_me { call.muted } else { p.muted },
            ring: call.rings.get(if is_me { ME } else { p.id.as_str() }),
            video,
        });
    }
    out
}

/// The slot on the stage: someone else's screen, else ours as sent.
pub fn stage_slot(board: &Board) -> Option<usize> {
    [REMOTE_SHARE, LOCAL_SHARE].into_iter().find(|s| board.slots.contains_key(s))
}

/// The stage: the shared screen when there is one, the tiles, the share's
/// starting line; `size` is the window's, `panel_w` the side panel's. The
/// tiles fit the stage's width beside the panel (the GPUI app's 49583c1):
/// the grid's always do, down to their smallest; under a share their one
/// row, too long for the stage even at its smallest, scrolls sideways
/// rather than running off it.
pub fn view(s: &Teams, call: &ActiveCall, size: [f32; 2], panel_w: f32, t: &Look) -> El {
    let board = &s.m.read().call.ui.video;
    let tiles = tiles(s, call, board);
    let stage = stage_slot(board);
    #[cfg(target_arch = "wasm32")]
    let stage = stage.or_else(|| (call.sharing && s.ui.web.slide.is_some()).then_some(LOCAL_SHARE));
    let layout = TileLayout::new(tiles.len(), stage.is_some(), Some(stage_w(size[0], panel_w)));
    let mut col_ = col().key("call-stage").grow(1.0).min_w(0.0).h_full().clip_rounded(0.0).items_center().justify_center().gap(16.0).padding(24.0);
    if let Some(slot) = stage {
        col_ = col_.child(share(s, call, slot, layout.w, size, panel_w, t));
    } else if call.sharing {
        col_ = col_.child(text("Starting your screen share…").key("call-share-starting").font(look::SMALL).color(t.secondary));
    }
    let rows = layout.rows(tiles.len());
    let mut tiles = tiles.into_iter();
    let grid = col().key("call-grid").gap(TILE_GAP).items_center().children(rows.into_iter().map(|n| row().gap(TILE_GAP).children(tiles.by_ref().take(n).map(|tile| tile_el(s, tile, &layout, t)))));
    let tiles = if stage.is_some() { strip(s, grid, t) } else { grid };
    col_.child(tiles)
}

/// The strip under a share, as wide as the stage, its row centred in it
/// while it fits and scrolling sideways once it can't. A mouse wheel's
/// turn scrolls it too, as the GPUI app's strip, which scrolls on x alone
/// and so takes the wheel's y: rune gives a mostly vertical delta to a
/// vertical viewport, of which the stage has none, so the strip takes
/// those; mostly sideways ones (Shift's, a trackpad's) it leaves to the
/// viewport and its momentum.
fn strip(s: &Teams, grid: El, t: &Look) -> El {
    let seen = s.ui.call_here.strip.clone();
    let viewport = col()
        .w_full()
        .scroll_x()
        .on_scroll_offset(move |at: ScrollPos| seen.set((at.offset[0], at.max[0])))
        .on_wheel(|s: &mut Teams, e: WheelEvent, tx: &mut Tx| s.strip_wheel(&e, tx))
        .child(grid);
    rune_kit::ScrollOverflow::new("call-strip", viewport).fill(t.canvas).build(&t.kit).w_full()
}

/// One tile, as the GPUI app's `call_tile`.
pub fn tile_el(s: &Teams, tile: Tile, layout: &TileLayout, t: &Look) -> El {
    let Tile { name, id, user_id, is_me, muted, ring, video } = tile;
    let k = &t.kit;
    // Over a picture the name is white on its dark wash, whatever the theme.
    let sending = is_me && s.m.read().call.call.as_ref().is_some_and(|c| c.camera);
    let screen = || el().key(format!("call-tile-video-{id}")).pin(Some(2.0), Some(2.0), Some(2.0), Some(2.0)).radius(k.radius.xl - 2.0);
    let picture = video.map(|v| v.picture(screen()));
    #[cfg(target_arch = "wasm32")]
    let picture = if sending { s.camera_frame().map(|frame| screen().child(frame)) } else { picture };
    let (ink, quiet) = if picture.is_some() { (k.c.white, k.c.white.alpha(0.75)) } else { (t.text, t.secondary) };
    // Kept inside the tile: a long name is cut short with an ellipsis,
    // "(You)" and the microphone's mark stay (each row gives its width to
    // what can't shrink first, the name taking what is left).
    let font = if layout.small { look::META } else { look::LABEL };
    // (Our own tile at its smallest, where "(You)" and the mark would
    // leave the name a letter's width, is "(You)" alone: a sliver of an
    // ellipsis before it says nothing.)
    let you_w = if layout.small { 32.0 } else { 38.0 };
    let name_room = layout.w - 20.0 - 12.0 - you_w - 4.0 - if muted { 19.0 } else { 0.0 };
    let mut label = row().gap(4.0).items_center().min_w(0.0).shrink();
    if !is_me || name_room >= 18.0 {
        label = label.child(t.name(&name).key(format!("tile-name-{id}")).font(font).color(ink).truncate().shrink().min_w(0.0));
    }
    if is_me {
        label = label.child(text("(You)").key(format!("tile-you-{id}")).font(font).color(quiet));
    }
    let label = row().max_w(layout.w - 20.0).min_w(0.0).px(6.0).gap(6.0).items_center().child(label).children(muted.then(|| icon(&icons::MIC_OFF, 13.0).key(format!("call-tile-muted-{id}")).color(k.c.danger.icon)));
    let base = el().key(format!("call-tile-{id}")).size(layout.w, layout.h()).radius(k.radius.xl).fill(k.c.bg_deep).border(2.0, t.border).clip_rounded(k.radius.xl);
    let body = match picture {
        Some(frame) => base.child(frame)
            .child(row().pin(Some(10.0), None, None, Some(8.0)).py(3.0).radius(k.radius.sm).fill(Color::BLACK.alpha(0.55)).child(label)),
        None => {
            let picture = user_id.as_ref().and_then(|u| s.m.read().media.picture(&Pic::Avatar(u.clone())));
            let face = crate::avatar::person(&name, &id, picture.as_ref(), layout.avatar);
            let inner = col().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).center().gap(if layout.small { 4.0 } else { 10.0 }).child(face).child(label);
            base.child(inner)
        }
    };
    // Our camera's background's state, while the camera is on.
    let body = body.children(sending.then(|| crate::call::prejoin::background_pill(s, &s.camera_background(), true, t)).flatten());
    // The ring over the hairline, lit while they talk.
    let lit = el().key(format!("call-tile-ring-{id}")).pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).radius(k.radius.xl).border(2.0, t.accent).inert();
    let lit = match ring {
        // Windowless scenes can paint before Rune samples live bindings.
        Some(live) => lit.opacity(live.get()).live_opacity(live),
        None => lit.opacity(0.0),
    };
    body.child(lit)
}

/// The shared screen in `slot`, letterboxed in what the surface leaves
/// it, zoomed and panned as the viewer has it.
fn share(s: &Teams, call: &ActiveCall, slot: usize, strip_w: f32, size: [f32; 2], panel_w: f32, t: &Look) -> El {
    let (stage_w, stage_h) = share_stage((size[0], size[1]), panel_w, strip_w);
    #[cfg(not(target_arch = "wasm32"))]
    let (frame, picture) = {
        let board = &s.m.read().call.ui.video;
        let Some(video) = board.slots.get(&slot) else { return el() };
        (video.size, el().native_surface(&video.surface, SurfaceFit::Fill))
    };
    #[cfg(target_arch = "wasm32")]
    let (frame, picture) = {
        let Some(slide) = &s.ui.web.slide else { return el() };
        (slide.size(), el().pixels_fit(slide, SurfaceFit::Fill))
    };
    let (fw, fh) = (frame.0 as f32, frame.1 as f32);
    let scale = letterbox((fw, fh), (stage_w, stage_h));
    let view = s.m.read().call.ui.share_view;
    let (w, h) = (fw * scale * view.zoom, fh * scale * view.zoom);
    // Centred in the stage, then panned.
    let left = (stage_w - w) / 2.0 + view.pan.0;
    let top = (stage_h - h) / 2.0 + view.pan.1;
    // Whose screen this is: ours as sent, or the one in the roster with a
    // share source.
    let sharer = if slot == LOCAL_SHARE {
        if cfg!(target_arch = "wasm32") { "Sample slide · No screen capture".to_owned() } else { "You are sharing your screen".to_owned() }
    } else {
        call.roster.iter().find(|p| !call.is_me(p) && p.share_source.is_some()).map(|p| format!("{} is sharing", t.shown(&p.name))).unwrap_or_else(|| "Shared screen".to_owned())
    };
    let cursor = if view.dragging() {
        Cursor::Grabbing
    } else if view.zoomed() {
        Cursor::Grab
    } else {
        Cursor::Default
    };
    // The wheel's and a press's points are the stage's own (from its
    // top-left), so the box zoomed in is the stage at the origin.
    let (origin, boxed) = ((0.0, 0.0), (stage_w, stage_h));
    let picture = picture.key("share-picture").size(w, h).pin(Some(left), Some(top), None, None).radius(12.0).inert();
    // The whole stage takes the drag, the double click and the grab
    // cursor, the letterbox's bars as well as the picture (the GPUI app's
    // share box).
    el().key("share-stage")
        .w(stage_w)
        .h(stage_h)
        .radius(12.0)
        .fill(Color::BLACK)
        .clip_rounded(12.0)
        .cursor(cursor)
        .on_drag(move |s: &mut Teams, d: &mut Drag, tx: &mut Tx| {
            s.share_drag(d);
            tx.instant();
        })
        .on_double_press(move |s: &mut Teams, tx: &mut Tx| {
            let at = s.m.read().call.ui.share_pressed_at;
            s.m.write_here().call.ui.share_view.toggle(at, origin, boxed);
            tx.instant();
        })
        .on_wheel(move |s: &mut Teams, e, tx| {
            s.share_wheel(crate::zoom::wheel_dy(&e), (e.x, e.y), origin, boxed);
            tx.instant();
            true
        })
        .on_magnify(move |s: &mut Teams, e, tx| {
            s.share_pinch(e.delta, (e.x, e.y), origin, boxed);
            tx.instant();
            true
        })
        .child(picture)
        .child(row().key("share-sharer").pin(Some(10.0), Some(10.0), None, None).px(8.0).py(3.0).radius(t.kit.radius.sm).fill(Color::BLACK.alpha(0.55)).child(text(sharer).key("share-sharer-text").font(look::META).color(t.kit.c.white)))
}

impl Teams {
    /// A wheel over the strip: a mostly vertical delta moves it sideways,
    /// down the wheel on towards its end. Whether it was taken.
    fn strip_wheel(&mut self, e: &WheelEvent, tx: &mut Tx) -> bool {
        let (x, max) = self.ui.call_here.strip.get();
        if e.dy.abs() <= e.dx.abs() || max <= 0.0 {
            return false;
        }
        let to = (x - e.dy).clamp(0.0, max);
        // Noted now, so a second turn before the next frame adds to it.
        self.ui.call_here.strip.set((to, max));
        tx.scroll_to_x("call-strip", to);
        true
    }

    /// A drag on the shared screen's stage: it pans while zoomed; a press
    /// notes where it landed in the stage, for a double click. The stage
    /// is drawn only where the call is, so the other window isn't told.
    fn share_drag(&mut self, d: &Drag) {
        let mut g = self.m.write_here();
        let ui = &mut g.call.ui;
        let view = &mut ui.share_view;
        match d.phase {
            Phase::Down => {
                ui.share_pressed_at = (d.x, d.y);
                if view.zoomed() {
                    view.begin_drag((0.0, 0.0));
                }
            }
            Phase::Move => {
                view.drag_to((d.dx, d.dy));
            }
            Phase::Up => {
                view.end_drag();
                view.dragged = false;
            }
        }
    }
}
