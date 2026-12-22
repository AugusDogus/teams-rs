//! Windows Graphics Capture, on the share thread. Only the system picker
//! can supply an item. Keep the system capture indicator and border.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use anyhow::{ensure, Context, Result};
use windows::core::{Interface, IInspectable};
use windows::Foundation::{TimeSpan, TypedEventHandler};
use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCapturePicker, GraphicsCaptureSession};
use windows::Graphics::DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat};
use windows::Win32::Graphics::{
    Direct3D::D3D_DRIVER_TYPE_HARDWARE,
    Direct3D11::*,
    Dxgi::IDXGIDevice,
};
use windows::Win32::System::WinRT::{
    Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
    RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED,
};
use windows::Win32::UI::{Shell::IInitializeWithWindow, WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId}};
use windows_future::AsyncStatus;

const INTERVAL: Duration = Duration::from_nanos(1_000_000_000 / 15);
const WAIT: Duration = Duration::from_millis(100);
const FORMAT: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;

pub struct ScreenFrame {
    pub width: usize,
    pub height: usize,
    pub rgb: Vec<u8>,
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: constructed only after RoInitialize on this thread.
        unsafe { RoUninitialize() }
    }
}

fn pick(stop: &AtomicBool) -> Result<Option<GraphicsCaptureItem>> {
    let picker = GraphicsCapturePicker::new()?;
    let owner: IInitializeWithWindow = picker.cast()?;
    // SAFETY: pass an existing top-level window of this process. Rune
    // continues pumping its messages while the share thread waits.
    unsafe {
        let window = GetForegroundWindow();
        let mut pid = 0;
        GetWindowThreadProcessId(window, Some(&mut pid));
        ensure!(pid == std::process::id(), "Bring Teams to the foreground and try sharing again");
        owner.Initialize(window)?;
    }
    let operation = picker.PickSingleItemAsync()?;
    while operation.Status()? == AsyncStatus::Started {
        if stop.load(Ordering::Relaxed) {
            operation.Cancel()?;
            return Ok(None);
        }
        std::thread::sleep(WAIT);
    }
    if operation.Status()? == AsyncStatus::Canceled {
        return Ok(None);
    }
    match operation.GetResults() {
        Ok(item) => Ok(Some(item)),
        // WinRT can also complete successfully with a null selection.
        Err(e) if e.code().is_ok() => Ok(None),
        Err(e) => Err(e.into()),
    }
}

struct Session {
    pool: Direct3D11CaptureFramePool,
    capture: GraphicsCaptureSession,
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.capture.Close();
        let _ = self.pool.Close();
    }
}

pub fn run_capture(frames: mpsc::SyncSender<ScreenFrame>, stop: Arc<AtomicBool>, on_ready: impl FnOnce()) -> Result<()> {
    // SAFETY: the dedicated share thread owns the apartment and all D3D
    // operations. The frame callbacks below only wake that thread.
    unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
    let _apartment = Apartment;
    ensure!(GraphicsCaptureSession::IsSupported()?, "Windows screen sharing is unavailable on this device");
    let Some(item) = pick(&stop)? else { return Ok(()) };
    if stop.load(Ordering::Relaxed) {
        return Ok(());
    }
    on_ready();
    let (mut device, mut context) = (None, None);
    // SAFETY: default adapter, valid output pointers, no custom feature levels.
    unsafe {
        D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, Default::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None, D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut context))?;
    }
    let device = device.context("D3D11 returned no capture device")?;
    let context = context.context("D3D11 returned no capture context")?;
    let dxgi: IDXGIDevice = device.cast()?;
    // SAFETY: dxgi is the live D3D device retained for the session.
    let runtime: IDirect3DDevice = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi)? }.cast()?;
    let mut size = item.Size()?;
    let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&runtime, FORMAT, 2, size)?;
    let session = Session { capture: pool.CreateCaptureSession(&item)?, pool };
    // Older Windows versions lack this property. Always rate-limit readback too.
    let _ = session.capture.SetMinUpdateInterval(TimeSpan { Duration: (INTERVAL.as_nanos() / 100) as i64 });
    let (wake, rx) = mpsc::sync_channel(1);
    let closed = Arc::new(AtomicBool::new(false));
    let ended = closed.clone();
    item.Closed(&TypedEventHandler::<GraphicsCaptureItem, IInspectable>::new(move |_, _| {
        ended.store(true, Ordering::Release);
        Ok(())
    }))?;
    session.pool.FrameArrived(&TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(move |_, _| {
        let _ = wake.try_send(());
        Ok(())
    }))?;
    session.capture.StartCapture()?;
    let mut next = Instant::now();
    let mut staging = None;
    while !stop.load(Ordering::Relaxed) && !closed.load(Ordering::Acquire) {
        match rx.recv_timeout(WAIT) {
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Ok(()) => {}
        }
        let frame = session.pool.TryGetNextFrame()?;
        let current = frame.ContentSize()?;
        if current.Width < 1 || current.Height < 1 || Instant::now() < next {
            frame.Close()?;
            continue;
        }
        if current != size {
            frame.Close()?;
            session.pool.Recreate(&runtime, FORMAT, 2, current)?;
            staging = None;
            size = current;
            continue;
        }
        next = Instant::now() + INTERVAL;
        let surface: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
        // SAFETY: the pool supplies a D3D11 BGRA texture until frame.Close.
        let texture: ID3D11Texture2D = unsafe { surface.GetInterface()? };
        let output = readback(&device, &context, &texture, &mut staging)?;
        frame.Close()?;
        if let Err(mpsc::TrySendError::Disconnected(_)) = frames.try_send(output) {
            break;
        }
    }
    Ok(())
}

fn readback(device: &ID3D11Device, context: &ID3D11DeviceContext, texture: &ID3D11Texture2D, staging: &mut Option<ID3D11Texture2D>) -> Result<ScreenFrame> {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    // SAFETY: staging has the same shape and format as the pool, and is
    // discarded on resize. No other thread uses the immediate context.
    let target = unsafe {
        texture.GetDesc(&mut desc);
        ensure!((1..=16384).contains(&desc.Width) && (1..=16384).contains(&desc.Height), "invalid capture texture size");
        if staging.is_none() {
            desc.Usage = D3D11_USAGE_STAGING;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            desc.BindFlags = 0;
            desc.MiscFlags = 0;
            device.CreateTexture2D(&desc, None, Some(staging))?;
        }
        let target = staging.as_ref().context("D3D11 returned no staging texture")?;
        context.CopyResource(target, texture);
        context.Map(target, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
        target
    };
    let (w, h) = (desc.Width as usize, desc.Height as usize);
    let scale = (1920. / w as f64).min(1080. / h as f64).min(1.);
    let width = ((w as f64 * scale) as usize).max(1);
    let height = ((h as f64 * scale) as usize).max(1);
    let mut rgb = Vec::with_capacity(width * height * 3);
    // SAFETY: D3D11_MAP_READ guarantees h rows of w BGRA pixels, with
    // RowPitch bytes between rows. Do not read padding. Unmap before reuse.
    unsafe {
        for y in 0..height {
            let offset = (y * h / height) * mapped.RowPitch as usize;
            let row = std::slice::from_raw_parts(mapped.pData.cast::<u8>().add(offset), w * 4);
            for x in 0..width {
                let i = (x * w / width) * 4;
                rgb.extend_from_slice(&[row[i + 2], row[i + 1], row[i]]);
            }
        }
        context.Unmap(target, 0);
    }
    Ok(ScreenFrame { width, height, rgb })
}
