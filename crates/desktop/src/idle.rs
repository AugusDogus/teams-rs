//! How long the session has gone without input, asked of the desktop:
//! the compositor's ext-idle-notify on Wayland (COSMIC, wlroots, KDE),
//! else over D-Bus Mutter's idle monitor on GNOME (which offers no
//! ext-idle-notify) or the screensaver service's session idle time on KDE.
//! What the presence service hears as "active" follows this, as the
//! official desktop client's does its machine's idle state; a client that
//! can't ask reports on its windows' focus instead.

use std::time::Duration;

#[cfg(target_os = "linux")]
pub async fn session_idle() -> anyhow::Result<Duration> {
    use anyhow::Context as _;
    if let Some(idle) = wayland::idle() {
        return Ok(idle);
    }
    let bus = zbus::Connection::session().await.context("connecting to the session bus for the idle time")?;
    let mutter = bus
        .call_method(
            Some("org.gnome.Mutter.IdleMonitor"),
            "/org/gnome/Mutter/IdleMonitor/Core",
            Some("org.gnome.Mutter.IdleMonitor"),
            "GetIdletime",
            &(),
        )
        .await;
    if let Ok(reply) = mutter {
        let ms: u64 = reply.body().deserialize().context("reading Mutter's idle time")?;
        return Ok(Duration::from_millis(ms));
    }
    let reply = bus
        .call_method(
            Some("org.freedesktop.ScreenSaver"),
            "/org/freedesktop/ScreenSaver",
            Some("org.freedesktop.ScreenSaver"),
            "GetSessionIdleTime",
            &(),
        )
        .await
        .context("no idle monitor answered (Mutter's or the screensaver's)")?;
    let secs: u32 = reply.body().deserialize().context("reading the screensaver's idle time")?;
    Ok(Duration::from_secs(u64::from(secs)))
}

/// The compositor's word on input, through ext-idle-notify-v1 on a Wayland
/// connection of our own: a thread waits for its "idled" (no input for
/// [`wayland::NOTICE`]) and "resumed" events.
#[cfg(target_os = "linux")]
mod wayland {
    use std::sync::{Arc, Mutex, OnceLock, Weak};
    use std::time::{Duration, Instant};
    use wayland_client::globals::{registry_queue_init, GlobalListContents};
    use wayland_client::protocol::{wl_registry::WlRegistry, wl_seat::WlSeat};
    use wayland_client::{Connection, Dispatch, QueueHandle};
    use wayland_protocols::ext::idle_notify::v1::client::ext_idle_notification_v1::{self, ExtIdleNotificationV1};
    use wayland_protocols::ext::idle_notify::v1::client::ext_idle_notifier_v1::ExtIdleNotifierV1;

    /// How long without input before the compositor says so; the idle
    /// time reported is this plus the time since.
    pub(super) const NOTICE: Duration = Duration::from_secs(30);

    /// Since when the session has been idle (None while there is input).
    type Since = Mutex<Option<Instant>>;

    /// The watcher, started on the first ask: None where the compositor
    /// offers no ext-idle-notify (GNOME), or there is no Wayland session.
    /// The worker owns the strong reference. Losing the connection returns
    /// us to D-Bus instead of reporting a permanently active session.
    static WATCH: OnceLock<Option<Weak<Since>>> = OnceLock::new();

    pub(super) fn idle() -> Option<Duration> {
        elapsed(WATCH.get_or_init(start).as_ref()?)
    }

    fn elapsed(watch: &Weak<Since>) -> Option<Duration> {
        let since = watch.upgrade()?;
        let since = since.lock().ok()?;
        Some(since.map_or(Duration::ZERO, |at| NOTICE + at.elapsed()))
    }

    #[test]
    fn idle_includes_the_notice_period_until_input_or_disconnect() {
        let since = Arc::new(Mutex::new(None));
        let watch = Arc::downgrade(&since);
        assert_eq!(elapsed(&watch), Some(Duration::ZERO));
        *since.lock().unwrap() = Some(Instant::now());
        assert!(elapsed(&watch).is_some_and(|idle| idle >= NOTICE));
        *since.lock().unwrap() = None;
        assert_eq!(elapsed(&watch), Some(Duration::ZERO));
        drop(since);
        assert_eq!(elapsed(&watch), None);
    }

    fn start() -> Option<Weak<Since>> {
        let since = Arc::new(Mutex::new(None));
        let (ready, ok) = std::sync::mpsc::channel();
        let state = State(since.clone());
        let spawned = std::thread::Builder::new().name("idle-watch".into()).spawn(move || {
            let mut state = state;
            let setup = (|| -> anyhow::Result<_> {
                let conn = Connection::connect_to_env()?;
                let (globals, mut queue) = registry_queue_init::<State>(&conn)?;
                let qh = queue.handle();
                let seat: WlSeat = globals.bind(&qh, 1..=1, ())?;
                let notifier: ExtIdleNotifierV1 = globals.bind(&qh, 1..=1, ())?;
                let notice_ms = u32::try_from(NOTICE.as_millis()).unwrap_or(u32::MAX);
                let notification = notifier.get_idle_notification(notice_ms, &seat, &qh, ());
                queue.roundtrip(&mut state)?;
                Ok((conn, queue, seat, notifier, notification))
            })();
            match setup {
                Ok((_conn, mut queue, _seat, _notifier, _notification)) => {
                    if ready.send(Ok(())).is_err() {
                        return;
                    }
                    loop {
                        if let Err(e) = queue.blocking_dispatch(&mut state) {
                            log::warn!("idle: the Wayland connection for the idle time closed ({e}); asking over D-Bus");
                            return;
                        }
                    }
                }
                Err(e) => {
                    let _ = ready.send(Err(e));
                }
            }
        });
        if let Err(e) = spawned {
            log::warn!("idle: couldn't start the idle watcher thread: {e}");
            return None;
        }
        match ok.recv_timeout(Duration::from_secs(2)) {
            Ok(Ok(())) => {
                log::info!("idle: the compositor reports input over ext-idle-notify");
                Some(Arc::downgrade(&since))
            }
            Ok(Err(e)) => {
                log::info!("idle: no ext-idle-notify here ({e:#}); asking over D-Bus");
                None
            }
            Err(_) => {
                log::warn!("idle: the compositor didn't answer within 2 s; asking over D-Bus");
                None
            }
        }
    }

    struct State(Arc<Since>);

    impl Dispatch<ExtIdleNotificationV1, ()> for State {
        fn event(state: &mut Self, _: &ExtIdleNotificationV1, event: ext_idle_notification_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
            let at = match event {
                ext_idle_notification_v1::Event::Idled => Some(Instant::now()),
                ext_idle_notification_v1::Event::Resumed => None,
                _ => return,
            };
            if let Ok(mut since) = state.0.lock() {
                *since = at;
            }
        }
    }

    impl Dispatch<WlRegistry, GlobalListContents> for State {
        fn event(_: &mut Self, _: &WlRegistry, _: <WlRegistry as wayland_client::Proxy>::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
    }

    impl Dispatch<WlSeat, ()> for State {
        fn event(_: &mut Self, _: &WlSeat, _: <WlSeat as wayland_client::Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
    }

    impl Dispatch<ExtIdleNotifierV1, ()> for State {
        fn event(_: &mut Self, _: &ExtIdleNotifierV1, _: <ExtIdleNotifierV1 as wayland_client::Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
    }
}

#[cfg(not(target_os = "linux"))]
pub async fn session_idle() -> anyhow::Result<Duration> {
    anyhow::bail!("no idle monitor on this platform")
}
