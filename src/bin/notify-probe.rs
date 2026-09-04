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

use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::{
    div, px, rgb, size, App, AppContext as _, Context, IntoElement, ParentElement, Render,
    SharedString, Styled, SystemNotification, Window, WindowBounds, WindowOptions,
};
use gpui::prelude::*;

const APP_ID: &str = "notify-probe";

/// Every log line (ours and gpui's) goes to stderr, to a file, and to the
/// window, since a launcher swallows stderr.
struct ProbeLog {
    lines: Arc<Mutex<Vec<String>>>,
    file: Mutex<Option<std::fs::File>>,
}

impl log::Log for ProbeLog {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Info
    }

    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let line = format!(
            "{} {} {}",
            chrono::Local::now().format("%H:%M:%S%.3f"),
            record.target().rsplit("::").next().unwrap_or(""),
            record.args()
        );
        eprintln!("{line}");
        if let Ok(mut file) = self.file.lock() {
            if let Some(file) = file.as_mut() {
                use std::io::Write as _;
                let _ = writeln!(file, "{line}");
            }
        }
        if let Ok(mut lines) = self.lines.lock() {
            lines.push(line);
        }
    }

    fn flush(&self) {}
}

fn log_path() -> Option<std::path::PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(std::path::Path::new(&home).join(".cache/notify-probe.log"))
}

struct Probe {
    log: Arc<Mutex<Vec<String>>>,
}

impl Probe {
    fn note(&mut self, line: impl Into<String>, cx: &mut Context<Self>) {
        log::info!("{}", line.into());
        cx.notify();
    }

    /// Redraw a few times a second so gpui's own log lines show up.
    fn start_refresh(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(250)).await;
            if this.update(cx, |_, cx| cx.notify()).is_err() {
                break;
            }
        })
        .detach();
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
                    // The app icon as the picture, as the client sends when
                    // it has no avatar for the sender.
                    image: teams_client::notify::installed_icon_path().map(gpui::SystemNotificationImage::Path),
                });
            });
            // `NOTIFY_PROBE_DISMISS=1`: take it back after four seconds, the
            // way the app does when its chat is opened.
            if std::env::var_os("NOTIFY_PROBE_DISMISS").is_some() {
                cx.background_executor().timer(Duration::from_secs(4)).await;
                let _ = this.update(cx, |this, cx| {
                    this.note("dismissing the notification (tag probe)", cx);
                    cx.dismiss_system_notification("probe");
                });
            }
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
            .child(div().text_color(rgb(0x999999)).child(format!(
                "log file: {}",
                log_path().map(|p| p.display().to_string()).unwrap_or_default()
            )))
            .children(
                self.log
                    .lock()
                    .map(|l| l.iter().rev().take(22).cloned().collect::<Vec<_>>())
                    .unwrap_or_default()
                    .into_iter()
                    .map(|l| div().text_size(px(11.5)).child(l)),
            )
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
    let lines: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let file = log_path().and_then(|p| std::fs::OpenOptions::new().create(true).append(true).open(p).ok());
    let logger: &'static ProbeLog = Box::leak(Box::new(ProbeLog { lines: lines.clone(), file: Mutex::new(file) }));
    let _ = log::set_logger(logger);
    log::set_max_level(log::LevelFilter::Info);
    log::info!("notify-probe starting (exe {:?})", std::env::current_exe().ok());
    ensure_desktop_entry();
    gpui_platform::application().run(move |cx: &mut App| {
        cx.set_app_identity(APP_ID, "Notify Probe");
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(size(px(560.), px(440.)), cx)),
            app_id: Some(APP_ID.into()),
            ..Default::default()
        };
        let window = cx
            .open_window(options, |window, cx| {
                window.set_window_title("Notify Probe");
                cx.new(|cx| {
                    let mut probe = Probe { log: lines.clone() };
                    probe.start_refresh(cx);
                    // `NOTIFY_PROBE_AUTO=1`: fire without a click (headless runs).
                    if std::env::var_os("NOTIFY_PROBE_AUTO").is_some() {
                        probe.schedule(cx);
                    }
                    probe
                })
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
