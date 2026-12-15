//! Read a bounded, non-recursive snapshot. Never pass local paths through
//! the Teams media cache, the reaction catalog or a fetch request.

use std::io::{Cursor, Read};
use std::path::Path;
use std::sync::Arc;

use image::{AnimationDecoder, RgbaImage, imageops};

use crate::media::anim::{Decoded, frame_delay};

const MAX_FILES: usize = 64;
const BUDGET: usize = 64 << 20;
const MAX_SIDE: u32 = 512;

pub(super) struct Candidate {
    pub name: String,
    pub bytes: Arc<[u8]>,
    pub grid: Decoded,
    pub chip: Decoded,
    pub cover: Decoded,
}

pub(super) struct Collection {
    pub entries: Vec<Candidate>,
    pub skipped: bool,
}

pub(super) fn read(folder: &Path, scale: f32) -> Result<Collection, &'static str> {
    let files = std::fs::read_dir(folder).map_err(|_| "Choose a folder of GIF, PNG or JPEG files.")?;
    let mut paths = Vec::new();
    let mut skipped = false;
    for item in files {
        let Ok(item) = item else {
            skipped = true;
            continue;
        };
        let path = item.path();
        let ext = path.extension().and_then(|s| s.to_str()).unwrap_or_default();
        if !["gif", "png", "jpg", "jpeg"].iter().any(|s| ext.eq_ignore_ascii_case(s)) || !item.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        if paths.len() == MAX_FILES {
            skipped = true;
            break;
        }
        paths.push(path);
    }
    paths.sort();
    let mut entries = Vec::new();
    let mut room = BUDGET;
    for path in paths {
        if let Some(candidate) = load(&path, room, scale) {
            room -= candidate.bytes.len() + candidate.grid.bytes() + candidate.chip.bytes() + candidate.cover.bytes();
            entries.push(candidate);
        } else {
            skipped = true;
        }
    }
    Ok(Collection { entries, skipped })
}

fn load(path: &Path, room: usize, scale: f32) -> Option<Candidate> {
    let name = path.file_name()?.to_str()?.to_owned();
    let mut bytes = Vec::new();
    let limit = room.min(super::super::new_emoji::MAX_BYTES);
    std::fs::File::open(path).ok()?.take(limit as u64 + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() > limit {
        return None;
    }
    // Reject large canvases before any frame is expanded. Charge the
    // unscaled work too, so a tiny compressed animation can't run forever.
    let cursor = Cursor::new(bytes.as_slice());
    let format = image::guess_format(&bytes).ok()?;
    if !matches!(format, image::ImageFormat::Png | image::ImageFormat::Gif | image::ImageFormat::Jpeg) {
        return None;
    }
    let (w, h) = image::ImageReader::with_format(cursor.clone(), format).into_dimensions().ok()?;
    if w.max(h) > MAX_SIDE || w.min(h) == 0 {
        return None;
    }
    let still = |image| image::Frames::new(Box::new(std::iter::once(Ok(image::Frame::new(image)))));
    let frames = match format {
        image::ImageFormat::Gif => image::codecs::gif::GifDecoder::new(cursor).ok()?.into_frames(),
        image::ImageFormat::Jpeg => still(image::load_from_memory_with_format(&bytes, format).ok()?.into_rgba8()),
        image::ImageFormat::Png => {
            let png = image::codecs::png::PngDecoder::new(cursor).ok()?;
            if png.is_apng().ok()? {
                png.apng().ok()?.into_frames()
            } else {
                still(image::DynamicImage::from_decoder(png).ok()?.into_rgba8())
            }
        }
        _ => return None,
    };
    let max_frames = (BUDGET / (w * h * 4) as usize).min(512);
    let mut remaining = (room - bytes.len()).min(12 << 20);
    let scale = if scale.is_finite() { scale.clamp(1.0, 4.0) } else { 1.0 };
    let stream = |points: f32| {
        let frame_box = (points * scale).round() as u32;
        Decoded { width: 0, height: 0, frames: Vec::new(), frame_box, cut: w.max(h) > frame_box }
    };
    let mut grid = stream(super::ART);
    let mut chip = stream(super::super::chips::FACE);
    let mut cover = stream(super::super::new_emoji::PREVIEW_SIDE);
    for (index, frame) in frames.enumerate() {
        if index >= max_frames {
            return None;
        }
        let frame = frame.ok()?;
        let delay = frame_delay(&frame);
        let mut source = frame.into_buffer();
        if source.dimensions() != (w, h) {
            return None;
        }
        // Pixels::set streams without mipmaps. Filter each size directly from
        // the composited frame on the worker, once, with transparent edges
        // premultiplied so invisible RGB cannot bleed into a small face.
        for p in source.pixels_mut() {
            let alpha = u16::from(p[3]);
            for c in &mut p.0[..3] {
                *c = ((u16::from(*c) * alpha + 127) / 255) as u8;
            }
        }
        for stream in [&mut grid, &mut chip, &mut cover] {
            let image = thumbnail(&source, stream.frame_box);
            remaining = remaining.checked_sub(image.len())?;
            (stream.width, stream.height) = image.dimensions();
            stream.frames.push((image.into_raw(), delay));
        }
    }
    if grid.frames.is_empty() {
        return None;
    }
    Some(Candidate { name, bytes: bytes.into(), grid, chip, cover })
}

fn thumbnail(source: &RgbaImage, side: u32) -> RgbaImage {
    let (w, h) = source.dimensions();
    let factor = (side as f32 / w.max(h) as f32).min(1.0);
    let size = |n| ((n as f32 * factor).round() as u32).max(1);
    let mut image = imageops::resize(source, size(w), size(h), imageops::FilterType::Lanczos3);
    for p in image.pixels_mut() {
        let alpha = u16::from(p[3]);
        if alpha != 0 && alpha < 255 {
            for c in &mut p.0[..3] {
                *c = ((u16::from(*c) * 255 + alpha / 2) / alpha).min(255) as u8;
            }
        }
    }
    image
}
