//! Manage accounts modal dialog: list every signed-in account, switch between
//! them, add another account, or sign out of an individual account with
//! inline confirmation.

use anomaly_rune_ui::{Button, ButtonTone, ModalPanel, ModalWidth};
use rune::{El, Tx, col, el, icon, row, text};
use rune_kit::Badge;

use crate::chrome;
use crate::icons;
use crate::layers::Layer;
use crate::look::Look;
use crate::state::Teams;

pub(crate) fn unread_pill(t: &Look, count: usize) -> El {
    let text_count = if count > 99 { "99+".to_owned() } else { count.to_string() };
    let fill = t.accent.alpha(1.0);
    let pill = rune_kit::Badge::new(text_count)
        .colors(fill, chrome::ink_on(&t.kit, fill), None)
        .build(&t.kit)
        .a11y_hidden()
        .h(20.0)
        .radius(10.0);
    if count < 10 { pill.w(20.0).px(0.0) } else { pill.px(6.0) }
}

/// Signed-in accounts submenu rendered from the profile menu.
pub(crate) fn accounts_submenu(
    t: &Look,
    model: &crate::state::Model,
    make_row: impl Fn(&Look, String) -> El,
) -> El {
    let k = &t.kit;
    let mut sub = chrome::menu(t).w(300.0).padding(6.0).gap(2.0);
    for (ix, acct) in model.accounts.entries.iter().enumerate() {
        let active = ix == model.accounts.active;
        let org = t.shown(&acct.org);
        let email = if acct.email.is_empty() { t.shown(&acct.name) } else { t.shown(&acct.email) };
        let picture = model.media.picture(&crate::media::Pic::Avatar(acct.user_id.clone()));
        let face = el()
            .size(36.0, 36.0)
            .shrink_by(0.0)
            .child(crate::avatar::person(&acct.name, &acct.user_id, picture.as_ref(), 36.0))
            .child(
                el()
                    .size(11.0, 11.0)
                    .radius(5.5)
                    .fill(crate::people::color(acct.availability.as_deref(), t))
                    .border(2.0, t.raised)
                    .pin(None, None, Some(-1.0), Some(-1.0)),
            );
        let mut a11y = format!("{org}, {email}");
        if active {
            a11y.push_str(", active");
        } else if acct.unread > 0 {
            a11y.push_str(&format!(", {} unread", acct.unread));
        }
        let id = acct.id.clone();
        let entry = make_row(t, format!("presence-account-{}", acct.id))
            .h(56.0)
            .px(12.0)
            .py(8.0)
            .gap(12.0)
            .label(a11y)
            .child(face)
            .child(
                col()
                    .min_w(0.0)
                    .grow(1.0)
                    .gap(2.0)
                    .child(text(org).font(k.ty.ui_medium).color(k.c.text_base).truncate())
                    .child(text(email).font(k.ty.text_xsmall).color(k.c.text_muted).truncate()),
            )
            .children(active.then(|| icon(&icons::CHECK, 16.0).color(t.accent)))
            .children((!active && acct.unread > 0).then(|| unread_pill(t, acct.unread)))
            .on_press(move |s: &mut Teams, tx: &mut Tx| s.switch_account_tx(&id, tx));
        sub = sub.child(entry);
    }
    if !model.accounts.entries.is_empty() {
        sub = sub.child(chrome::menu_separator(t));
    }
    let add = make_row(t, "presence-account-add".into())
        .label("Add account")
        .child(icon(&icons::PLUS, 16.0).color(k.c.icon_muted))
        .child(text("Add account").font(k.ty.ui).color(k.c.text_base).truncate().shrink().grow(1.0))
        .on_press(|s: &mut Teams| {
            s.close_layer(Layer::PresenceMenu);
            s.start_add_account();
        });
    let manage = make_row(t, "presence-account-manage".into())
        .label("Manage accounts")
        .child(icon(&icons::USER_COG, 16.0).color(k.c.icon_muted))
        .child(text("Manage accounts").font(k.ty.ui).color(k.c.text_base).truncate().shrink().grow(1.0))
        .on_press(|s: &mut Teams| s.open_manage_accounts());
    sub.child(add).child(manage)
}

/// State of the Manage accounts dialog while open.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ManageAccountsDialog {
    /// Account id currently showing inline sign-out confirmation.
    pub confirming_remove: Option<String>,
}

pub fn view(s: &Teams, d: &ManageAccountsDialog) -> El {
    let model = s.m.read();
    let t = Look::current();
    let k = &t.kit;
    let accounts = &model.accounts;
    let can_add = s.svc.live() && s.svc.canary().is_none() && !accounts.adding;
    let live = s.live_copy() && s.svc.canary().is_none();

    let mut list = col().key("manage-accounts-list").w_full().gap(8.0);
    if accounts.entries.is_empty() {
        list = list.child(
            text("No accounts are signed in yet.")
                .font(k.ty.ui)
                .color(k.c.text_muted)
                .py(12.0),
        );
    } else {
        for (ix, acct) in accounts.entries.iter().enumerate() {
            let active = ix == accounts.active;
            let org = t.shown(&acct.org);
            let email = if acct.email.is_empty() {
                t.shown(&acct.name)
            } else {
                t.shown(&acct.email)
            };
            let picture = model.media.picture(&crate::media::Pic::Avatar(acct.user_id.clone()));
            let face = el()
                .size(38.0, 38.0)
                .shrink_by(0.0)
                .child(crate::avatar::person(&acct.name, &acct.user_id, picture.as_ref(), 38.0))
                .child(
                    el()
                        .size(11.0, 11.0)
                        .radius(5.5)
                        .fill(crate::people::color(acct.availability.as_deref(), &t))
                        .border(2.0, t.raised)
                        .pin(None, None, Some(-1.0), Some(-1.0)),
                );
            let status_badge = if active {
                Some(Badge::new("Active").colors(t.accent.alpha(0.16), t.accent_text, None).build(k))
            } else if acct.unread > 0 {
                let count = if acct.unread > 99 { "99+".to_owned() } else { acct.unread.to_string() };
                let fill = t.accent.alpha(1.0);
                Some(Badge::new(format!("{count} unread")).colors(fill, chrome::ink_on(k, fill), None).build(k))
            } else {
                None
            };
            let confirming = d.confirming_remove.as_deref() == Some(acct.id.as_str());
            let acct_id = acct.id.clone();
            let controls = if confirming {
                let cancel = Button::new("Cancel")
                    .key(format!("manage-cancel-{}", acct.id))
                    .tone(ButtonTone::Ghost)
                    .on_press(|s: &mut Teams| {
                        if let Some(dialog) = s.ui.layers.manage_accounts.as_mut() {
                            dialog.confirming_remove = None;
                        }
                    })
                    .build(t.paint());
                let confirm_id = acct_id.clone();
                let confirm = Button::new("Confirm sign out")
                    .key(format!("manage-confirm-{}", acct.id))
                    .tone(ButtonTone::Danger)
                    .on_press(move |s: &mut Teams, tx: &mut Tx| s.sign_out_account(&confirm_id, tx))
                    .build(t.paint());
                row().gap(6.0).items_center().child(cancel).child(confirm)
            } else {
                let mut actions = row().gap(6.0).items_center();
                if !active {
                    let switch_id = acct_id.clone();
                    let switch = Button::new("Switch")
                        .key(format!("manage-switch-{}", acct.id))
                        .tone(ButtonTone::Ghost)
                        .on_press(move |s: &mut Teams, tx: &mut Tx| s.switch_account_tx(&switch_id, tx))
                        .build(t.paint());
                    actions = actions.child(switch);
                }
                if live {
                    let ask_id = acct_id.clone();
                    let sign_out = Button::new("Sign out")
                        .key(format!("manage-signout-{}", acct.id))
                        .tone(ButtonTone::GhostMuted)
                        .on_press(move |s: &mut Teams| {
                            if let Some(dialog) = s.ui.layers.manage_accounts.as_mut() {
                                dialog.confirming_remove = Some(ask_id.clone());
                            }
                        })
                        .build(t.paint());
                    actions = actions.child(sign_out);
                }
                actions
            };
            let card = row()
                .key(format!("manage-account-{}", acct.id))
                .w_full()
                .px(12.0)
                .py(10.0)
                .gap(12.0)
                .items_center()
                .fill(k.c.layer_01)
                .radius(k.radius.md)
                .border(1.0, if active { t.accent.alpha(0.45) } else { k.c.border_muted })
                .child(face)
                .child(
                    col()
                        .min_w(0.0)
                        .grow(1.0)
                        .gap(2.0)
                        .child(
                            row()
                                .gap(8.0)
                                .items_center()
                                .child(text(org).font(k.ty.ui_medium).color(k.c.text_base).truncate())
                                .children(status_badge),
                        )
                        .child(text(email).font(k.ty.text_xsmall).color(k.c.text_muted).truncate()),
                )
                .child(controls);
            list = list.child(card);
        }
    }

    let helper_note = if accounts.adding {
        Some(
            row()
                .key("manage-accounts-adding")
                .gap(8.0)
                .items_center()
                .pt(4.0)
                .child(crate::sidebar::loader(s, "manage-add-loader", 14.0, &t).label("Waiting for sign-in window"))
                .child(text("Finish signing in from the sign-in window.").font(k.ty.text_xsmall).color(k.c.text_muted)),
        )
    } else if !s.svc.live() {
        Some(
            row()
                .key("manage-accounts-note")
                .gap(6.0)
                .items_center()
                .pt(4.0)
                .child(icon(&icons::INFO, 14.0).color(k.c.icon_muted))
                .child(text("Adding or removing accounts requires the live app.").font(k.ty.text_xsmall).color(k.c.text_muted)),
        )
    } else {
        None
    };

    let body = col()
        .w_full()
        .gap(10.0)
        .child(
            text("All signed-in accounts stay connected in the background for live notifications, combined unread badges, and instant switching.")
                .font(k.ty.text_xsmall)
                .color(k.c.text_muted)
                .wrap(),
        )
        .child(list)
        .children(helper_note);

    let close = Button::new("Close")
        .key("manage-accounts-close")
        .tone(ButtonTone::Ghost)
        .on_press(|s: &mut Teams| s.close_layer(Layer::ManageAccounts))
        .build(t.paint());
    let add = Button::new(if accounts.adding { "Signing in…" } else { "Add account" })
        .key("manage-accounts-add")
        .tone(ButtonTone::Primary)
        .disabled(!can_add)
        .on_press(|s: &mut Teams| s.start_add_account())
        .build(t.paint());

    let panel = ModalPanel::new("manage-accounts-dialog", "Accounts", ModalWidth::Medium)
        .body(body)
        .button(close)
        .button(add);
    chrome::form(&t, "manage-accounts", panel)
}
