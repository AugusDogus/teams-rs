//! The pictures' own worker thread, beside rune's decoder. It decodes an
//! animation's every frame, samples screenshots and turns a picture into
//! PNG for the clipboard. Results wait in a queue the poll takes
//! (`Media::take_done`), and each wakes the window. The thread starts with
//! the first job and ends with the window's media.

use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use rune::Waker;
use rune::image::{CopyPixels, Image, ImageId};

use super::Pic;
use super::anim::{self, Decoded, Source};

/// Work for the thread.
pub enum Job {
    /// Every frame of an animation, at most `limit` bytes decoded, each
    /// fitted to `frame_box` pixels (`anim::frame_box`).
    Animation { pic: Pic, source: Source, limit: usize, frame_box: u32 },
    /// Sample a decoded message picture for the background of a page.
    Page { pic: Pic, image: Image },
    /// A picture's bytes as PNG, for Copy image (`full`: its full size).
    Png { oid: String, full: bool, bytes: Vec<u8> },
}

/// What came of a job.
pub enum Done {
    Animation { pic: Pic, result: Result<Decoded, anim::Still> },
    Page { pic: Pic, id: ImageId, ground: Option<[u8; 3]> },
    Png { oid: String, full: bool, result: Result<Vec<u8>, String> },
}

pub struct Worker {
    jobs: Option<Sender<Job>>,
    shared: Arc<Shared>,
    wake: Waker,
}

struct Shared {
    done: Mutex<Vec<Done>>,
    /// Jobs handed over and not yet done, for [`Worker::wait`].
    pending: Mutex<usize>,
    idle: Condvar,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Worker {
    pub fn new(wake: Waker) -> Worker {
        Worker { jobs: None, shared: Arc::new(Shared { done: Mutex::new(Vec::new()), pending: Mutex::new(0), idle: Condvar::new() }), wake }
    }

    /// Hand `job` to the thread, starting it if need be. A thread that
    /// can't be had answers the job at once with why.
    pub fn run(&mut self, job: Job) {
        if self.jobs.is_none() {
            self.jobs = self.start();
        }
        *lock(&self.shared.pending) += 1;
        let refused = match &self.jobs {
            Some(jobs) => jobs.send(job).err().map(|e| e.0),
            None => Some(job),
        };
        if let Some(job) = refused {
            let why = "the pictures' worker thread isn't running".to_owned();
            self.shared.finish(match job {
                Job::Animation { pic, .. } => Done::Animation { pic, result: Err(anim::Still::Failed(why)) },
                Job::Page { pic, image } => Done::Page { pic, id: image.id(), ground: None },
                Job::Png { oid, full, .. } => Done::Png { oid, full, result: Err(why) },
            });
        }
    }

    fn start(&self) -> Option<Sender<Job>> {
        let (jobs, inbox) = channel::<Job>();
        let (shared, wake) = (self.shared.clone(), self.wake.clone());
        let spawned = std::thread::Builder::new().name("teams-rune-media".into()).spawn(move || {
            for job in inbox {
                shared.finish(work(job));
                wake();
            }
        });
        match spawned {
            Ok(_) => Some(jobs),
            Err(e) => {
                log::warn!("the pictures' worker thread didn't start ({e}); animations stay still and Copy image fails");
                None
            }
        }
    }

    /// Whether a job is done and waits to be taken.
    pub fn has_done(&self) -> bool {
        !lock(&self.shared.done).is_empty()
    }

    /// What the thread finished since last asked, in the order it did.
    pub fn take_done(&self) -> Vec<Done> {
        std::mem::take(&mut *lock(&self.shared.done))
    }

    /// Block until every job handed over is done: for tests and scenes,
    /// whose windows nothing wakes.
    pub fn wait(&self) {
        let mut pending = lock(&self.shared.pending);
        while *pending > 0 {
            pending = self.shared.idle.wait(pending).unwrap_or_else(PoisonError::into_inner);
        }
    }
}

impl Shared {
    fn finish(&self, done: Done) {
        lock(&self.done).push(done);
        let mut pending = lock(&self.pending);
        *pending = pending.saturating_sub(1);
        if *pending == 0 {
            self.idle.notify_all();
        }
    }
}

fn work(job: Job) -> Done {
    match job {
        Job::Animation { pic, source, limit, frame_box } => Done::Animation { pic, result: anim::decode_source(&source, limit, frame_box) },
        Job::Page { pic, image } => {
            let ground = image.pixels().with_copy_pixels(page_ground).flatten();
            Done::Page { pic, id: image.id(), ground }
        }
        Job::Png { oid, full, bytes } => Done::Png { oid, full, result: to_png(&bytes) },
    }
}

/// Screenshots and documents usually have a flat background across at
/// least half the image. Sample the decoded pixels, allowing two
/// colour bins for JPEG noise. Opaque pixels are the same in both forms.
fn page_ground(pixels: CopyPixels<'_>) -> Option<[u8; 3]> {
    let (w, h, bytes) = match &pixels {
        CopyPixels::Straight { width, height, bytes } => (*width, *height, bytes.as_ref()),
        CopyPixels::PremulMip0 { width, height, bytes } => (*width, *height, *bytes),
    };
    let mut bins = std::collections::HashMap::<[u8; 3], (u32, [u32; 3])>::new();
    let mut total = 0;
    let rgba = bytes.as_chunks::<4>().0;
    for y in (0..h).step_by((h / 48).max(1) as usize) {
        for x in (0..w).step_by((w / 64).max(1) as usize) {
            total += 1;
            let [r, g, b, 255] = rgba[(y * w + x) as usize] else { continue };
            let (count, sum) = bins.entry([r >> 4, g >> 4, b >> 4]).or_default();
            *count += 1;
            for (sum, part) in sum.iter_mut().zip([r, g, b]) {
                *sum += u32::from(part);
            }
        }
    }
    let mut fullest: Vec<_> = bins.into_values().collect();
    fullest.sort_unstable_by(|a, b| b.cmp(a));
    let (count, sum) = *fullest.first()?;
    let flat = fullest.iter().take(2).map(|(count, _)| count).sum::<u32>() * 2 >= total;
    flat.then(|| sum.map(|part| (part / count) as u8))
}

/// `bytes` (a PNG, JPEG, GIF or WebP; a GIF's first frame) as PNG.
pub fn to_png(bytes: &[u8]) -> Result<Vec<u8>, String> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Ok(bytes.to_vec());
    }
    let image = image::load_from_memory(bytes).map_err(|e| format!("the picture didn't decode: {e}"))?;
    let mut out = std::io::Cursor::new(Vec::new());
    image.write_to(&mut out, image::ImageFormat::Png).map_err(|e| format!("the picture didn't encode as PNG: {e}"))?;
    Ok(out.into_inner())
}
