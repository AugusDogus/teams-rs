//! The palette drawn (the GPUI app's `render_search_overlay`): a card
//! near the window's top over the scrim, ours on rune-kit's tokens as
//! deadbolt draws its own (the kit's dialog surface, glass while it is on),
//! its kit plain text field after the
//! submenu's crumb (an Anomaly status pill), the people picked for a new group, the
//! rows by group (the highlighted one lit, the words searched for standing
//! out in a row's second line, a shortcut as a kit keycap), and the keys
//! along its foot as keycaps.

use rune::{El, ScrollSpec, Span, col, el, icon, rich, row, text};
use rune_kit::{ControlSize, ListRow, TextInput};

use super::{Item, Leading, SearchMode};
use crate::chrome;
use crate::look::Look;
use crate::state::Teams;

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
        SearchMode::Status => Some("Set status"),
        SearchMode::AddMember(_) => Some("Add people"),
        SearchMode::AddToCall => Some("Add to call"),
    };

    let mut rows = col().key("palette-rows").role("listbox").label("Search results").w_full().padding(6.0).gap(1.0);
    let mut flat = 0usize;
    let mut active = None;
    for (g, group) in groups.into_iter().enumerate() {
        if group.items.is_empty() {
            continue;
        }
        rows = rows.child(col().key(format!("palette-group-{g}")).px(8.0).pt(8.0).pb(2.0).child(text(group.label).font(t.kit.ty.small_medium).color(t.kit.c.text_faint)));
        for item in group.items {
            if flat == highlighted {
                active = Some(item.key.clone());
            }
            rows = rows.child(item_view(s, item, flat == highlighted, &query, &t));
            flat += 1;
        }
    }
    let people_mode = matches!(p.mode, SearchMode::People | SearchMode::AddMember(_) | SearchMode::AddToCall | SearchMode::NewGroup);
    if total == 0 && p.in_flight > 0 {
        rows = rows.child(row().key("palette-searching").padding(16.0).gap(8.0).items_center().child(crate::sidebar::loader(s, "palette-searching-spinner", 13.0, &t)).child(text("Searching…").font(t.kit.ty.ui).color(t.tertiary)));
    } else if total == 0 {
        let note = match (people_mode, query.is_empty()) {
            (true, true) => "Type a name to find someone",
            (true, false) if query.chars().count() < 2 => "Keep typing…",
            (_, false) => "No matches",
            _ => "Nothing here yet",
        };
        rows = rows.child(col().key("palette-empty").padding(16.0).child(text(note).font(t.kit.ty.ui).color(t.tertiary)));
    }
    // As tall as its rows, shrinking to scroll when the panel reaches its
    // height (a grown viewport would take no room in a panel sized by its
    // content).
    let results = col().key("palette-results").w_full().shrink().min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(rows);
    let results = crate::scrollbar::watch(s, crate::scrollbar::Surface::Plain(crate::scrollbar::Plain::Palette), results);

    let k = &t.kit;
    let field_menu = |s: &mut Teams, p: rune::PointerPress, tx: &mut rune::Tx| s.open_field_menu(crate::menus::field::Field::Palette, (p.x, p.y), tx);
    let field = TextInput::new(&p.field).plain().width(None)
        .placeholder("Search people and chats")
        .text_style(k.ty.ui)
        .on_edit(|s: &mut Teams| &mut s.ui.palette.field)
        .on_change(|s: &mut Teams, tx| s.palette_changed(tx))
        .on_key(|s: &mut Teams, ev, tx| s.palette_key(ev, tx))
        .on_secondary_press(field_menu)
        .build(k)
        .key("palette-field")
        .role("combobox")
        .label("Search people and chats")
        .expanded(true)
        .controls("palette-rows")
        .on_secondary_press(field_menu)
        .grow(1.0)
        .min_w(0.0);
    let field = match active {
        Some(key) => field.active_descendant(key),
        None => field,
    };
    let crumb = crumb.map(|c| anomaly_rune_ui::StatusPill::new(c).key("palette-crumb").build(t.paint()));
    let header = row()
        .w_full()
        .px(12.0)
        .h(44.0)
        .gap(8.0)
        .items_center()
        .child(icon(k.glyph.search, 16.0).color(k.c.icon_muted))
        .children(crumb)
        .child(field)
        .children((p.in_flight > 0).then(|| crate::sidebar::loader(s, "palette-spinner", 14.0, &t)));

    // The people picked for the new group, each with a way out.
    let draft = (p.mode == SearchMode::NewGroup && !p.group_draft.is_empty()).then(|| {
        let mut chips = row().w_full().px(12.0).py(6.0).gap(6.0).flex_wrap().items_center();
        for (ix, person) in p.group_draft.iter().enumerate() {
            let picture = s.m.read().media.picture(&crate::media::Pic::Avatar(person.object_id.clone()));
            let face = crate::avatar::person(&person.display_name, &person.object_id, picture.as_ref(), 18.0);
            let chip = chrome::recipient(&t, face, &person.display_name, move |s| {
                if ix < s.ui.palette.group_draft.len() {
                    s.ui.palette.group_draft.remove(ix);
                }
            });
            chips = chips.child(chip.key(format!("group-pick-{}", person.object_id)));
        }
        col().w_full().child(chips).child(hairline(&t))
    });

    let kbd = |keys: &[&str], what: &str| row().gap(6.0).items_center().child(t.hint(what, keys)).child(text(what.to_owned()).font(k.ty.small).color(k.c.text_faint));
    let footer = row()
        .key("palette-keys")
        .w_full()
        .h(32.0)
        .px(12.0)
        .gap(14.0)
        .items_center()
        .child(kbd(&["↑", "↓"], "Navigate"))
        .child(kbd(&["↵"], "Open"))
        .children((p.mode != SearchMode::All).then(|| kbd(&["⌫"], "Back")))
        .child(kbd(&["Esc"], "Close"));

    let top = 90.0;
    #[cfg(target_arch = "wasm32")]
    let top = if crate::web::compact(s.ui.web.width) { 12.0 } else { top };
    let panel = col().key("palette").role("dialog").label("Search").mt(top).mb(16.0).w_full().max_w(560.0).max_h(460.0).shrink().min_h(0.0).radius(12.0);
    let panel = chrome::overlay(&t, panel)
        .outline(1.0, -1.0, t.border)
        .clip_rounded(12.0)
        .on_press(|_: &mut Teams| {}).cursor(rune::Cursor::Default)
        .child(header)
        .child(hairline(&t))
        .children(draft)
        .child(results)
        .child(hairline(&t))
        .child(footer);
    // At once, as deadbolt's ⌘K: no entrance; the scrim dims the window
    // as a dialog's does (over glass, blurring it too).
    let backdrop = col()
        .key("palette-backdrop")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .px(12.0)
        .pb(12.0)
        .items_center()
        .fill(t.scrim)
        .transition(chrome::instant())
        .modal(false, Teams::close_search)
        .modal_scope("interaction-scope")
        .on_press(Teams::close_search)
        .cursor(rune::Cursor::Default)
        .child(panel);
    let backdrop = if t.glass { backdrop.backdrop_blur(teams_model::theme::BACKDROP_BLUR) } else { backdrop };
    Some(backdrop)
}

/// One row: its leading face or glyph, its title (and where a message
/// was), its second line with the words searched for in bold, and its
/// shortcut or time.
fn item_view(s: &Teams, item: Item, selected: bool, query: &str, t: &Look) -> El {
    let k = &t.kit;
    // ListRow hides its custom title and accessories from assistive technology.
    // Build the accessible label from the same masked strings we draw.
    let mut label = if item.named { t.shown(&item.title).into_owned() } else { item.title };
    let name = text(label.clone()).blur(if item.named { t.name_blur() } else { 0.0 });
    let rest = item.title_rest.map(|rest| {
        label.push(' ');
        match rest.split_once(' ') {
            Some((word, chat)) if t.streamer => {
                label.push_str(&format!("{word} {}", t.shown(chat)));
                row().gap(4.0).shrink().min_w(0.0)
                    .child(text(word.to_owned()).font(k.ty.ui).color(k.c.text_muted))
                    .child(t.name(chat).font(k.ty.ui).color(k.c.text_muted).truncate().shrink())
            }
            _ => {
                label.push_str(&rest);
                text(rest).font(k.ty.ui).color(k.c.text_muted).truncate().shrink()
            }
        }
    });
    let subtitle = item.subtitle.map(|sub| {
        let sub = if t.streamer { crate::streamer::scramble_names(&sub, &s.known_names(crate::state::Pane::Main)) } else { sub };
        label.push_str(&format!(", {sub}"));
        let spans = teams_core::util::term_spans(&sub, query).into_iter().map(|r| Span::new(r.start, r.end).weight(600.0).color(t.text)).collect();
        rich(sub, spans).font(k.ty.text_xsmall).color(k.c.text_faint).truncate().w_full()
    });
    if let Some(hint) = &item.trailing {
        label.push_str(&format!(", {hint}"));
    }
    let trailing = item.action.shortcut().map(|command| t.hint("shortcut", &s.shortcut_caps(command)))
        .or_else(|| item.trailing.map(|hint| text(hint).font(k.ty.small).color(k.c.text_faint)));
    let action = item.action;
    let mut result = ListRow::new(label)
        .key(item.key)
        .control_size(ControlSize::Small)
        .selected(selected)
        .leading(leading(s, &item.leading, t))
        .title_with(move |font, ink| {
            let title = row().w_full().gap(4.0).child(name.font(font).color(ink).truncate().shrink()).children(rest);
            col().w_full().child(title).children(subtitle)
        })
        .on_press(move |s: &mut Teams, tx: &mut rune::Tx| s.run_palette_action(action.clone(), tx));
    if let Some(hint) = trailing {
        result = result.trailing_accessory(hint);
    }
    chrome::keeps_focus(result.build(k).role("option"))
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
        Leading::Glyph(glyph) => slot().child(icon(*glyph, 15.0).color(t.kit.c.icon_muted)),
        Leading::Badge(glyph) => slot().radius(13.0).fill(t.accent).child(icon(*glyph, 14.0).color(t.on_accent)),
        Leading::Dot(availability) => slot().child(el().size(10.0, 10.0).radius(5.0).fill(crate::people::color(Some(*availability), t))),
    }
}

fn hairline(t: &Look) -> El {
    rune_kit::Divider::horizontal().build(&t.kit)
}
