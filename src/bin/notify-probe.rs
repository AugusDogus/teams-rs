//! A testbed for desktop notification clicks, apart from the Teams app:
//! one window, one button that shows a notification three seconds later
//! (time to switch away), and a log of what happens when it's clicked:
//! the response, the activation token (with `RUST_LOG=info`, gpui's own
//! lines about receiving and spending it), and whether the window ended
//! up active. Installs `notify-probe.desktop`, so it can be launched from
//! a launcher exactly like the app, which is where the shell's startup
//! sequence (the busy cursor) comes into play.
//!
//! Run: `RUST_LOG=info notify-probe` (or from the launcher), press the
//! button, switch to another window, click the notification.

use std::time::Duration;

use gpui::{
    div, px, rgb, size, App, AppContext as _, Context, IntoElement, ParentElement, Render,
    SharedString, Styled, SystemNotification, Window, WindowBounds, WindowOptions,
};
use gpui::prelude::*;

const APP_ID: &str = "notify-probe";

struct Probe {
    log: Vec<String>,
}

impl Probe {
    fn note(&mut self, line: impl Into<String>, cx: &mut Context<Self>) {
        let line = format!("{} {}", chrono::Local::now().format("%H:%M:%S%.3f"), line.into());
        log::info!("{line}");
        self.log.push(line);
        cx.notify();
    }

    fn schedule(&mut self, cx: &mut Context<Self>) {
        self.note("notification in 3 s: switch to another window now", cx);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(3)).await;
            let _ = this.update(cx, |this, cx| {
                this.note("showing the notification", cx);
                cx.show_system_notification(SystemNotification {
                    tag: SharedString::from("probe"),
                    title: SharedString::from("Notify probe"),
                    body: SharedString::from("Click me: the window should come forward, no busy cursor."),
                    actions: Vec::new(),
                });
            });
        })
        .detach();
    }
}

impl Render for Probe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(16.))
            .bg(rgb(0x1e1e1e))
            .text_color(rgb(0xeeeeee))
            .text_size(px(13.))
            .child(
                div()
                    .id("notify")
                    .px(px(12.))
                    .py(px(8.))
                    .rounded(px(6.))
                    .bg(rgb(0x3355aa))
                    .cursor_pointer()
                    .child("Notify in 3 s (switch away, then click the notification)")
                    .on_click(cx.listener(|this, _, _, cx| this.schedule(cx))),
            )
            .child(div().text_color(rgb(0x999999)).child(format!(
                "app id {APP_ID}; window active: {}",
                window.is_window_active()
            )))
            .children(self.log.iter().rev().take(24).map(|l| div().text_size(px(12.)).child(l.clone())))
    }
}

fn ensure_desktop_entry() {
    let Some(home) = std::env::var_os("HOME") else { return };
    let Ok(exe) = std::env::current_exe() else { return };
    let share = std::env::var_os("XDG_DATA_HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::Path::new(&home).join(".local/share"));
    let entry = format!(
        "[Desktop Entry]\nType=Application\nName=Notify Probe\nComment=Notification click testbed\nExec={} %U\nIcon=teams-client\nTerminal=false\nCategories=Development;\nStartupWMClass={APP_ID}\nStartupNotify=true\n",
        exe.display()
    );
    let path = share.join(format!("applications/{APP_ID}.desktop"));
    if std::fs::read_to_string(&path).ok().as_deref() != Some(entry.as_str()) {
        if let Err(e) = std::fs::create_dir_all(share.join("applications")).and_then(|()| std::fs::write(&path, entry)) {
            log::warn!("couldn't install the desktop entry at {}: {e}", path.display());
        }
    }
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    ensure_desktop_entry();
    gpui_platform::application().run(|cx: &mut App| {
        cx.set_app_identity(APP_ID, "Notify Probe");
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(size(px(560.), px(440.)), cx)),
            app_id: Some(APP_ID.into()),
            ..Default::default()
        };
        let window = cx
            .open_window(options, |window, cx| {
                window.set_window_title("Notify Probe");
                cx.new(|_| Probe { log: Vec::new() })
            })
            .expect("open the probe window");
        cx.on_system_notification_response(move |response, cx| {
            let _ = window.update(cx, |probe, window, cx| {
                probe.note(format!("response: tag {:?}, action {:?}", response.tag, response.action_id), cx);
                cx.activate(true);
                window.activate_window();
                probe.note(format!("activate_window() called; active now: {}", window.is_window_active()), cx);
            });
        });
    });
}
