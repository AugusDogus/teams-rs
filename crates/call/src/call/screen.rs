//! Screen share capture: xdg-desktop-portal ScreenCast (the user picks a
//! monitor/window in the desktop's own dialog) feeding a PipeWire video stream.
//! Frames arrive as BGRx (or RGBx), get converted to RGB for the H.264 encoder.

use std::os::fd::OwnedFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use anyhow::{Context, Result};
use pipewire as pw;
use pw::spa;

/// One captured frame, RGB8.
pub struct ScreenFrame {
    pub width: usize,
    pub height: usize,
    pub rgb: Vec<u8>,
}

/// The portal session behind a capture. The desktop shows its "sharing"
/// indicator for as long as the session is open, and open it stays until
/// closed (the connection outlives the share), so the session is kept and
/// closed when the capture ends.
type PortalSession = ashpd::desktop::Session<ashpd::desktop::screencast::Screencast>;

/// Ask the portal for a source; returns the session, the PipeWire node and
/// the remote fd.
async fn open_portal() -> Result<(PortalSession, u32, OwnedFd)> {
    use ashpd::desktop::screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType};
    use ashpd::desktop::PersistMode;
    let proxy = Screencast::new().await.context("screencast portal")?;
    let session = proxy.create_session(Default::default()).await.context("portal session")?;
    proxy
        .select_sources(
            &session,
            SelectSourcesOptions::default()
                .set_cursor_mode(CursorMode::Embedded)
                .set_sources(SourceType::Monitor | SourceType::Window)
                .set_multiple(false)
                .set_persist_mode(PersistMode::DoNot),
        )
        .await
        .context("select sources")?;
    let response = proxy
        .start(&session, None, Default::default())
        .await
        .context("portal start")?
        .response()
        .context("portal start response")?;
    let stream = response
        .streams()
        .first()
        .context("no screen source selected")?
        .to_owned();
    let fd = proxy
        .open_pipe_wire_remote(&session, Default::default())
        .await
        .context("open pipewire remote")?;
    Ok((session, stream.pipe_wire_node_id(), fd))
}

/// Run the portal + PipeWire capture on the current thread until `stop` is
/// set; frames go to `frames`. `on_ready` runs once the user confirms a
/// source in the portal picker. Blocks.
pub fn run_capture(frames: mpsc::SyncSender<ScreenFrame>, stop: Arc<AtomicBool>, on_ready: impl FnOnce()) -> Result<()> {
    // ashpd runs on its own async-io reactor thread; blocking here is fine.
    let (session, node_id, fd) = futures::executor::block_on(open_portal())?;
    if stop.load(Ordering::Relaxed) {
        let _ = futures::executor::block_on(session.close());
        return Ok(());
    }
    log::info!("screen share: pipewire node {node_id}");
    on_ready();

    pw::init();
    let mainloop = pw::main_loop::MainLoopRc::new(None).context("pw mainloop")?;
    let context = pw::context::ContextBox::new(mainloop.loop_(), None).context("pw context")?;
    let core = context.connect_fd(fd, None).context("pw connect")?;

    struct State {
        format: spa::param::video::VideoInfoRaw,
        frames: mpsc::SyncSender<ScreenFrame>,
        stop: Arc<AtomicBool>,
        rgb: Vec<u8>,
    }
    let stream = pw::stream::StreamBox::new(
        &core,
        "teams-screen-share",
        pw::properties::properties! {
            *pw::keys::MEDIA_TYPE => "Video",
            *pw::keys::MEDIA_CATEGORY => "Capture",
            *pw::keys::MEDIA_ROLE => "Screen",
        },
    )
    .context("pw stream")?;
    let state = State {
        format: Default::default(),
        frames,
        stop: stop.clone(),
        rgb: Vec::new(),
    };
    let _listener = stream
        .add_local_listener_with_user_data(state)
        .param_changed(|_, st, id, param| {
            let Some(param) = param else { return };
            if id != spa::param::ParamType::Format.as_raw() {
                return;
            }
            let Ok((mt, mst)) = spa::param::format_utils::parse_format(param) else { return };
            if mt != spa::param::format::MediaType::Video || mst != spa::param::format::MediaSubtype::Raw {
                return;
            }
            if st.format.parse(param).is_ok() {
                log::info!(
                    "screen share format: {:?} {}x{}",
                    st.format.format(),
                    st.format.size().width,
                    st.format.size().height
                );
            }
        })
        .process(|stream, st| {
            let Some(mut buffer) = stream.dequeue_buffer() else { return };
            let datas = buffer.datas_mut();
            let Some(data) = datas.first_mut() else { return };
            let size = data.chunk().size() as usize;
            let stride = data.chunk().stride() as usize;
            let Some(bytes) = data.data() else { return };
            if size == 0 {
                return;
            }
            let (w, h) = (st.format.size().width as usize, st.format.size().height as usize);
            if w == 0 || h == 0 {
                return;
            }
            let fmt = st.format.format();
            let bgr_order = fmt == spa::param::video::VideoFormat::BGRx || fmt == spa::param::video::VideoFormat::BGRA;
            let stride = if stride == 0 { w * 4 } else { stride };
            st.rgb.resize(w * h * 3, 0);
            for y in 0..h {
                let row = &bytes[y * stride..];
                for x in 0..w {
                    let p = &row[x * 4..x * 4 + 4];
                    let o = (y * w + x) * 3;
                    if bgr_order {
                        st.rgb[o] = p[2];
                        st.rgb[o + 1] = p[1];
                        st.rgb[o + 2] = p[0];
                    } else {
                        st.rgb[o] = p[0];
                        st.rgb[o + 1] = p[1];
                        st.rgb[o + 2] = p[2];
                    }
                }
            }
            // Drop the frame if the encoder is behind (bounded channel).
            let _ = st.frames.try_send(ScreenFrame { width: w, height: h, rgb: st.rgb.clone() });
            if st.stop.load(Ordering::Relaxed) {
                // Nothing else to do here; the loop is quit from a timer below.
            }
        })
        .register()
        .context("pw listener")?;

    let obj = spa::pod::object!(
        spa::utils::SpaTypes::ObjectParamFormat,
        spa::param::ParamType::EnumFormat,
        spa::pod::property!(spa::param::format::FormatProperties::MediaType, Id, spa::param::format::MediaType::Video),
        spa::pod::property!(spa::param::format::FormatProperties::MediaSubtype, Id, spa::param::format::MediaSubtype::Raw),
        spa::pod::property!(
            spa::param::format::FormatProperties::VideoFormat,
            Choice,
            Enum,
            Id,
            spa::param::video::VideoFormat::BGRx,
            spa::param::video::VideoFormat::BGRx,
            spa::param::video::VideoFormat::RGBx,
            spa::param::video::VideoFormat::BGRA,
            spa::param::video::VideoFormat::RGBA
        ),
        spa::pod::property!(
            spa::param::format::FormatProperties::VideoSize,
            Choice,
            Range,
            Rectangle,
            spa::utils::Rectangle { width: 1280, height: 720 },
            spa::utils::Rectangle { width: 1, height: 1 },
            spa::utils::Rectangle { width: 4096, height: 4096 }
        ),
        spa::pod::property!(
            spa::param::format::FormatProperties::VideoFramerate,
            Choice,
            Range,
            Fraction,
            spa::utils::Fraction { num: 15, denom: 1 },
            spa::utils::Fraction { num: 0, denom: 1 },
            spa::utils::Fraction { num: 60, denom: 1 }
        ),
    );
    let values: Vec<u8> = spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &spa::pod::Value::Object(obj),
    )
    .map_err(|e| anyhow::anyhow!("pod serialize: {e:?}"))?
    .0
    .into_inner();
    let mut params = [spa::pod::Pod::from_bytes(&values).context("pod")?];
    stream
        .connect(
            spa::utils::Direction::Input,
            Some(node_id),
            pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS,
            &mut params,
        )
        .context("pw stream connect")?;

    // Poll the stop flag from inside the loop so the thread can exit cleanly.
    let weak = mainloop.downgrade();
    let stop2 = stop.clone();
    let timer = mainloop.loop_().add_timer(move |_| {
        if stop2.load(Ordering::Relaxed) {
            if let Some(ml) = weak.upgrade() {
                ml.quit();
            }
        }
    });
    timer
        .update_timer(Some(Duration::from_millis(200)), Some(Duration::from_millis(200)))
        .into_result()
        .context("pw timer")?;
    mainloop.run();
    let _ = stream.disconnect();
    // The session closed, the desktop's sharing indicator goes with it.
    if let Err(e) = futures::executor::block_on(session.close()) {
        log::warn!("closing the screen share portal session: {e}");
    }
    log::info!("screen share capture stopped");
    Ok(())
}
