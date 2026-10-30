//! The palette drawn (the GPUI app's `render_search_overlay`): a dialog on
//! the glass near the window's top over the dimmed backdrop, its field
//! with the submenu's crumb, the people picked for a new group, the rows
//! by group (the highlighted one lit, the words searched for standing out
//! in a row's second line), and the keys along its foot.

use rune::{Cursor, El, LoopSpec, ScrollSpec, Span, TextStyle, col, el, icon, rich, row, text, text_input};

use super::{Item, Leading, SearchMode};
use crate::look::{self, Look};
use crate::menu;
use crate::state::Teams;

const TITLE: TextStyle = TextStyle::new(13.5, 400.0).lh(21.8);
const SUBTITLE: TextStyle = TextStyle::new(11.5, 400.0).lh(18.6);
const LABEL: TextStyle = TextStyle::new(11.0, 500.0).lh(17.8);
const KEY: TextStyle = TextStyle::new(10.5, 400.0).lh(14.0);

/// The palette over the window, while it is open.
pub fn view(s: &Teams) -> Option<El> {
    let p = &s.ui.palette;
    if !p.open {
        return None;
    }
    let t = Look::current();
    let groups = s.palette_groups();
    let total: usize = groups.iter().map(|g| g.items.len()).sum();
    let highlighted = p.ix.min(total.saturating_sub(1));
    let query = p.field.text.trim().trim_start_matches('>').trim().to_owned();
    let crumb = match &p.mode {
        SearchMode::All => None,
        SearchMode::People => Some("New chat"),
        SearchMode::NewGroup => Some("New group"),
        SearchMode::Forward(_) => Some("Forward to"),
        SearchMode::Status => Some("Set status"),
        SearchMode::AddMember(_) => Some("Add people"),
        SearchMode::AddToCall => Some("Add to call"),
    };

    let mut rows = col().key("palette-rows").w_full().padding(6.0).gap(1.0);
    let mut flat = 0usize;
    for (g, group) in groups.into_iter().enumerate() {
        if group.items.is_empty() {
            continue;
        }
        rows = rows.child(col().key(format!("palette-group-{g}")).px(8.0).pt(8.0).pb(2.0).child(text(group.label).font(LABEL).color(t.tertiary)));
        for item in group.items {
            rows = rows.child(item_view(s, item, flat == highlighted, &query, &t));
            flat += 1;
        }
    }
    let people_mode = matches!(p.mode, SearchMode::People | SearchMode::AddMember(_) | SearchMode::AddToCall | SearchMode::NewGroup);
    if total == 0 && p.in_flight > 0 {
        rows = rows.child(row().key("palette-searching").padding(16.0).gap(8.0).items_center().child(spinner(13.0, &t)).child(text("Searching…").font(menu::ROW).color(t.tertiary)));
    } else if total == 0 {
        let note = match (people_mode, query.is_empty()) {
            (true, true) => "Type a name to find someone",
            (true, false) if query.chars().count() < 2 => "Keep typing…",
            (_, false) => "No matches",
            _ => "Nothing here yet",
        };
        rows = rows.child(col().key("palette-empty").padding(16.0).child(text(note).font(menu::ROW).color(t.tertiary)));
    }
    // As tall as its rows, shrinking to scroll when the panel reaches its
    // height (a grown viewport would take no room in a panel sized by its
    // content).
    let results = col().key("palette-results").w_full().shrink().min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(rows);

    let field = text_input(&p.field, TITLE)
        .key("palette-field")
        .single_line()
        .grow(1.0)
        .min_w(0.0)
        .color(t.text)
        .placeholder("Search people and chats", t.tertiary)
        .caret(t.text, t.selection)
        .on_edit(|s: &mut Teams| &mut s.ui.palette.field)
        .on_input_change(|s: &mut Teams, tx| s.palette_changed(tx))
        .on_input_key(|s: &mut Teams, ev, tx| s.palette_key(ev, tx));
    let crumb = crumb.map(|c| row().key("palette-crumb").px(7.0).h(22.0).radius(6.0).fill(t.sidebar_item).items_center().child(text(c).font(KEY.lh(16.0)).color(t.secondary)));
    let header = row()
        .w_full()
        .px(12.0)
        .h(44.0)
        .gap(8.0)
        .items_center()
        .child(icon(&crate::icons::component::SEARCH, 16.0).color(t.tertiary))
        .children(crumb)
        .child(field)
        .children((p.in_flight > 0).then(|| spinner(14.0, &t)));

    // The people picked for the new group, each with a way out.
    let draft = (p.mode == SearchMode::NewGroup && !p.group_draft.is_empty()).then(|| {
        let mut chips = row().w_full().px(12.0).py(6.0).gap(6.0).flex_wrap().items_center();
        for (ix, person) in p.group_draft.iter().enumerate() {
            let picture = s.m.read().media.picture(&crate::media::Pic::Avatar(person.object_id.clone()));
            chips = chips.child(
                row()
                    .key(format!("group-pick-{}", person.object_id))
                    .h(24.0)
                    .pl(4.0)
                    .pr(6.0)
                    .gap(5.0)
                    .items_center()
                    .radius(12.0)
                    .fill(t.sidebar_item)
                    .hover(t.overlay_strong)
                    .cursor(Cursor::Pointer)
                    .child(crate::avatar::person(&person.display_name, &person.object_id, picture.as_ref(), 18.0))
                    .child(t.name(&person.display_name).font(KEY.lh(16.0)).color(t.text))
                    .child(icon(&crate::icons::X, 11.0).color(t.tertiary))
                    .on_press(move |s: &mut Teams| {
                        if ix < s.ui.palette.group_draft.len() {
                            s.ui.palette.group_draft.remove(ix);
                        }
                    }),
            );
        }
        col().w_full().child(chips).child(hairline(&t))
    });

    let kbd = |keys: &str, what: &str| {
        row()
            .gap(5.0)
            .items_center()
            .child(row().px(5.0).h(18.0).radius(4.0).border(1.0, t.border).items_center().child(text(keys).font(KEY).color(t.secondary)))
            .child(text(what).font(SUBTITLE.lh(16.0)).color(t.ghost))
    };
    let footer = row()
        .key("palette-keys")
        .w_full()
        .h(32.0)
        .px(12.0)
        .gap(14.0)
        .items_center()
        .child(kbd("↑↓", "Navigate"))
        .child(kbd("↵", "Open"))
        .children((p.mode != SearchMode::All).then(|| kbd("⌫", "Back")))
        .child(kbd("Esc", "Close"));

    let panel = menu::dialog_glass(&t, col().key("palette").role("dialog").label("Search").mt(90.0).w(560.0).max_h(460.0).radius(12.0))
        .border(1.0, t.border_strong)
        .clip_rounded(12.0)
        .on_press(|_: &mut Teams| {})
        .child(header)
        .child(hairline(&t))
        .children(draft)
        .child(results)
        .child(hairline(&t))
        .child(footer);
    let backdrop = col()
        .key("palette-backdrop")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .items_center()
        .fill(look::color(t.theme.backdrop()))
        .backdrop_blur(teams_model::theme::BACKDROP_BLUR)
        .modal(false, Teams::close_search)
        .on_press(Teams::close_search)
        .child(panel);
    Some(backdrop)
}

/// One row: its leading face or glyph, its title (and where a message
/// was), its second line with the words searched for in bold, and its
/// shortcut or time.
fn item_view(s: &Teams, item: Item, selected: bool, query: &str, t: &Look) -> El {
    let named = if item.named { t.name(&item.title) } else { text(item.title) };
    let mut title = row().gap(4.0).min_w(0.0).child(named.font(TITLE).color(t.text).truncate().shrink());
    if let Some(rest) = item.title_rest {
        title = match rest.split_once(' ') {
            // "in" and the chat's title, a name.
            Some((word, chat)) if t.streamer => title.child(text(word.to_owned()).font(TITLE).color(t.secondary)).child(t.name(chat).font(TITLE).color(t.secondary).truncate().shrink()),
            _ => title.child(text(rest).font(TITLE).color(t.secondary).truncate().shrink()),
        };
    }
    // The names a found message's text holds, scrambled in streamer mode.
    let subtitle = item.subtitle.map(|sub| if t.streamer { crate::streamer::scramble_names(&sub, &s.known_names(crate::state::Pane::Main)) } else { sub });
    let subtitle = subtitle.map(|sub| {
        let spans = teams_core::util::term_spans(&sub, query).into_iter().map(|r| Span::new(r.start, r.end).weight(600.0).color(t.text)).collect();
        rich(sub, spans).font(SUBTITLE).color(t.tertiary).truncate().shrink()
    });
    let action = item.action;
    let r = row()
        .key(item.key)
        .role("option")
        .h(40.0)
        .px(8.0)
        .gap(10.0)
        .radius(7.0)
        .items_center()
        .cursor(Cursor::Pointer)
        .child(leading(s, &item.leading, t))
        .child(col().grow(1.0).min_w(0.0).child(title).children(subtitle))
        .children(item.trailing.map(|hint| text(hint).font(SUBTITLE).color(t.ghost)))
        .on_press_tx(move |s: &mut Teams, tx| s.run_palette_action(action.clone(), tx));
    if selected { r.fill(t.sidebar_item) } else { r.hover(t.sidebar_item) }
}

/// A row's 26 pt lead.
fn leading(s: &Teams, lead: &Leading, t: &Look) -> El {
    let slot = || col().size(26.0, 26.0).center();
    match lead {
        Leading::Chat(id) => match s.m.read().sidebar.find(id) {
            Some(chat) => crate::avatar::Face::of(chat, &s.m.read().media).el(26.0),
            None => crate::avatar::disc(id, id, 26.0),
        },
        Leading::Person { id, name } => {
            let picture = s.m.read().media.picture(&crate::media::Pic::Avatar(id.clone()));
            crate::avatar::person(name, id, picture.as_ref(), 26.0)
        }
        Leading::Glyph(glyph) => slot().child(icon(*glyph, 15.0).color(t.secondary)),
        Leading::Badge(glyph) => slot().radius(13.0).fill(t.accent).child(icon(*glyph, 14.0).color(rune::Color::WHITE)),
        Leading::Dot(availability) => slot().child(menu::dot(crate::people::color(Some(*availability), t), 10.0)),
    }
}

fn hairline(t: &Look) -> El {
    el().w_full().h(1.0).fill(t.border)
}

/// The GPUI app's quiet spinner: a three-quarter ring turning once a
/// second.
fn spinner(size: f32, t: &Look) -> El {
    icon(&crate::icons::LOADER_CIRCLE, size).color(t.tertiary).looping(LoopSpec::rotation(1.0))
}
