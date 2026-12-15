//! Read a bounded, non-recursive snapshot. Never pass local paths through
//! the Teams media cache, the reaction catalog or a fetch request.

use std::io::{Cursor, Read};
use std::path::Path;
use std::sync::Arc;

use image::AnimationDecoder;

use crate::media::anim::{Decoded, decode_frames};

const MAX_FILES: usize = 64;
const BUDGET: usize = 64 << 20;
const MAX_SIDE: u32 = 512;
const BOX: u32 = 96;

pub(super) struct Candidate {
    pub name: String,
    pub bytes: Arc<[u8]>,
    pub decoded: Decoded,
}

pub(super) struct Collection {
    pub entries: Vec<Candidate>,
    pub skipped: bool,
}

pub(super) fn read(folder: &Path) -> Result<Collection, &'static str> {
    let files = std::fs::read_dir(folder).map_err(|_| "Choose a folder of GIF or PNG files.")?;
    let mut paths = Vec::new();
    let mut skipped = false;
    for item in files {
        let Ok(item) = item else {
            skipped = true;
            continue;
        };
        let path = item.path();
        let ext = path.extension().and_then(|s| s.to_str()).unwrap_or_default();
        if !(ext.eq_ignore_ascii_case("gif") || ext.eq_ignore_ascii_case("png")) || !item.file_type().is_ok_and(|kind| kind.is_file()) {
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
        if let Some(candidate) = load(&path, room) {
            room -= candidate.bytes.len() + candidate.decoded.bytes();
            entries.push(candidate);
        } else {
            skipped = true;
        }
    }
    Ok(Collection { entries, skipped })
}

fn load(path: &Path, room: usize) -> Option<Candidate> {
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
    if !matches!(format, image::ImageFormat::Png | image::ImageFormat::Gif) {
        return None;
    }
    let (w, h) = image::ImageReader::with_format(cursor.clone(), format).into_dimensions().ok()?;
    if w.max(h) > MAX_SIDE || w.min(h) == 0 {
        return None;
    }
    let frames = match format {
        image::ImageFormat::Gif => image::codecs::gif::GifDecoder::new(cursor).ok()?.into_frames(),
        image::ImageFormat::Png => {
            let png = image::codecs::png::PngDecoder::new(cursor).ok()?;
            if png.is_apng().ok()? {
                png.apng().ok()?.into_frames()
            } else {
                let image = image::DynamicImage::from_decoder(png).ok()?.into_rgba8();
                image::Frames::new(Box::new(std::iter::once(Ok(image::Frame::new(image)))))
            }
        }
        _ => return None,
    };
    let max_frames = (BUDGET / (w * h * 4) as usize).min(512);
    let frames = image::Frames::new(Box::new(frames.take(max_frames + 1)));
    let decoded = decode_frames(frames, (room - bytes.len()).min(12 << 20), BOX).ok()?;
    if decoded.frames.len() > max_frames {
        return None;
    }
    Some(Candidate { name, bytes: bytes.into(), decoded })
}
