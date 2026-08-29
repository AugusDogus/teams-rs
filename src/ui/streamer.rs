//! Streamer mode: people's names are drawn blurred, as if behind frosted
//! glass, so a screen recording doesn't leak who you talk to.
//!
//! GPUI has no blur filter, so the blur is rendered on the CPU once per
//! distinct (name, font, size, colour, scale): the name is shaped and
//! rasterised with cosmic-text, Gaussian-blurred, tinted, and kept as an
//! image. Drawing it is then a single textured quad per name, whether it
//! sits in the chrome ([`redacted`]) or inline in a message body, where a
//! mention becomes an `<img>` whose URL the [`SmudgeHttp`] client answers
//! from the cache ([`redact_mentions`]). It has to be a URL: the HTML view
//! fetches every image source over HTTP.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::io::Cursor;
use std::sync::{Arc, Mutex, OnceLock};

use cosmic_text::{Attrs, Buffer, Family, FontSystem, Metrics, Shaping, Style, SwashCache, SwashContent, Weight};
use futures::future::BoxFuture;
use gpui::http_client::http::HeaderValue;
use gpui::http_client::{AsyncBody, HttpClient, Request, Response, Url};
use gpui::prelude::*;
use gpui::{
    canvas, div, point, px, size, AnyElement, Bounds, Corners, FontStyle, Hsla, RenderImage, Rgba,
    SharedString, Window,
};
use image::{Frame, RgbaImage};

/// Blur radius (sigma) as a fraction of the font size; ~2.5 px at 14 px.
const SIGMA_EM: f32 = 0.26;
/// Blurring spreads the ink thin; scale alpha back up so the smudge reads
/// at about the weight of the text it replaces.
const ALPHA_GAIN: f32 = 2.4;

/// Everything that decides what a smudge looks like, in device pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct SmudgeStyle {
    pub family: String,
    pub weight: u16,
    pub italic: bool,
    pub font_size: f32,
    pub line_height: f32,
    pub color: Rgba,
    pub scale: f32,
}

impl SmudgeStyle {
    /// The style for text drawn with the window's current text style.
    pub fn from_window(window: &Window) -> Self {
        let style = window.text_style();
        let rem = window.rem_size();
        let font_size = style.font_size.to_pixels(rem);
        let line_height = style.line_height.to_pixels(style.font_size, rem);
        Self::new(window, &style.font().family, style.font_weight.0, style.font_style, f32::from(font_size), f32::from(line_height), style.color)
    }

    /// The style for text of an explicit size/colour, in the window's font.
    pub fn new(window: &Window, family: &str, weight: f32, font_style: FontStyle, font_size: f32, line_height: f32, color: Hsla) -> Self {
        let scale = window.scale_factor();
        Self {
            family: family.to_string(),
            weight: weight.round() as u16,
            italic: !matches!(font_style, FontStyle::Normal),
            font_size: font_size * scale,
            line_height: line_height * scale,
            color: Rgba::from(color),
            scale,
        }
    }

    /// Blur sigma in device pixels.
    fn sigma(&self) -> f32 {
        (self.font_size * SIGMA_EM).max(0.8)
    }

    /// Key for a smudge with `pad_x`/`pad_y` device pixels of margin around
    /// the text box for the blur to bleed into.
    fn key(&self, text: &str, pad_x: u32, pad_y: u32) -> Key {
        Key {
            text: text.to_string(),
            pad_x,
            pad_y,
            family: self.family.clone(),
            weight: self.weight,
            italic: self.italic,
            font_size_c: (self.font_size * 100.).round() as u32,
            line_height_c: (self.line_height * 100.).round() as u32,
            color: color_bytes(self.color),
        }
    }
}

fn color_bytes(c: Rgba) -> [u8; 4] {
    [c.r, c.g, c.b, c.a].map(|v| (v.clamp(0., 1.) * 255.).round() as u8)
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Key {
    text: String,
    pad_x: u32,
    pad_y: u32,
    family: String,
    weight: u16,
    italic: bool,
    font_size_c: u32,
    line_height_c: u32,
    color: [u8; 4],
}

impl Key {
    fn hash64(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.hash(&mut h);
        h.finish()
    }
}

/// A rendered smudge, in device pixels. `pad_x`/`pad_y` is the margin on
/// each side beyond where the text itself would sit.
pub struct Smudge {
    pub pad_x: u32,
    pub pad_y: u32,
    pub width: u32,
    pub height: u32,
    /// Straight-alpha RGBA.
    rgba: RgbaImage,
    png: OnceLock<Vec<u8>>,
    render: OnceLock<Arc<RenderImage>>,
}

impl Smudge {
    fn render_image(&self) -> Arc<RenderImage> {
        self.render
            .get_or_init(|| {
                // RenderImage wants BGRA with straight alpha.
                let mut bgra = self.rgba.clone();
                for px in bgra.pixels_mut() {
                    px.0.swap(0, 2);
                }
                Arc::new(RenderImage::new(vec![Frame::new(bgra)]))
            })
            .clone()
    }

    fn png(&self) -> Vec<u8> {
        self.png
            .get_or_init(|| {
                let mut out = Cursor::new(Vec::new());
                let _ = self.rgba.write_to(&mut out, image::ImageFormat::Png);
                out.into_inner()
            })
            .clone()
    }
}

struct Fonts {
    system: FontSystem,
    swash: SwashCache,
}

struct Registry {
    smudges: HashMap<Key, Arc<Smudge>>,
    /// URL → key, for smudges embedded in HTML as `<img>`.
    by_url: HashMap<String, Key>,
}

static FONTS: Mutex<Option<Fonts>> = Mutex::new(None);
static REGISTRY: Mutex<Option<Registry>> = Mutex::new(None);
/// Cap on cached smudges; past it the cache simply starts over.
const CACHE_CAP: usize = 4000;
/// Origin of smudge image URLs; `.invalid` can never resolve, so nothing
/// leaks if a request ever got past [`SmudgeHttp`].
const URL_ORIGIN: &str = "https://smudge.invalid/";

fn with_registry<R>(f: impl FnOnce(&mut Registry) -> R) -> R {
    let mut guard = REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
    let reg = guard.get_or_insert_with(|| Registry { smudges: HashMap::new(), by_url: HashMap::new() });
    f(reg)
}

fn smudge_for(key: &Key) -> Arc<Smudge> {
    if let Some(s) = with_registry(|r| r.smudges.get(key).cloned()) {
        return s;
    }
    let s = Arc::new(rasterize(key));
    with_registry(|r| {
        if r.smudges.len() >= CACHE_CAP {
            r.smudges.clear();
            r.by_url.clear();
        }
        r.smudges.insert(key.clone(), s.clone());
    });
    s
}

/// Shape, rasterise, blur and tint `key.text`.
fn rasterize(key: &Key) -> Smudge {
    let font_size = key.font_size_c as f32 / 100.;
    let line_height = key.line_height_c as f32 / 100.;
    let sigma = (font_size * SIGMA_EM).max(0.8);
    let (pad_x, pad_y) = (key.pad_x, key.pad_y);

    let mut guard = FONTS.lock().unwrap_or_else(|e| e.into_inner());
    let fonts = guard.get_or_insert_with(|| Fonts { system: FontSystem::new(), swash: SwashCache::new() });
    let Fonts { system, swash } = fonts;

    let family = if key.family.starts_with('.') || key.family.is_empty() {
        Family::SansSerif
    } else {
        Family::Name(&key.family)
    };
    let attrs = Attrs::new()
        .family(family)
        .weight(Weight(key.weight))
        .style(if key.italic { Style::Italic } else { Style::Normal });
    let mut buffer = Buffer::new(system, Metrics::new(font_size, line_height));
    buffer.set_size(None, None);
    buffer.set_text(&key.text, &attrs, Shaping::Advanced, None);
    buffer.shape_until_scroll(system, false);

    let text_w = buffer.layout_runs().map(|r| r.line_w).fold(0f32, f32::max).ceil() as u32;
    let width = text_w + 2 * pad_x;
    let height = line_height.ceil() as u32 + 2 * pad_y;
    let mut mask = vec![0f32; (width * height) as usize];
    for run in buffer.layout_runs() {
        for glyph in run.glyphs {
            let phys = glyph.physical((0., 0.), 1.0);
            let Some(img) = swash.get_image(system, phys.cache_key) else { continue };
            if img.content != SwashContent::Mask {
                continue;
            }
            let gx = phys.x + img.placement.left + pad_x as i32;
            let gy = run.line_y.round() as i32 + phys.y - img.placement.top + pad_y as i32;
            for row in 0..img.placement.height as i32 {
                let y = gy + row;
                if y < 0 || y >= height as i32 {
                    continue;
                }
                for col in 0..img.placement.width as i32 {
                    let x = gx + col;
                    if x < 0 || x >= width as i32 {
                        continue;
                    }
                    let a = img.data[(row * img.placement.width as i32 + col) as usize] as f32 / 255.;
                    let dst = &mut mask[(y as u32 * width + x as u32) as usize];
                    *dst = (*dst + a).min(1.);
                }
            }
        }
    }
    let blurred = gaussian_blur(&mask, width as usize, height as usize, sigma);

    let [r, g, b, a] = key.color;
    let mut rgba = RgbaImage::new(width, height);
    for (i, p) in rgba.pixels_mut().enumerate() {
        let alpha = (blurred[i] * ALPHA_GAIN).min(1.) * (a as f32 / 255.);
        *p = image::Rgba([r, g, b, (alpha * 255.).round() as u8]);
    }
    Smudge { pad_x, pad_y, width, height, rgba, png: OnceLock::new(), render: OnceLock::new() }
}

/// Separable Gaussian blur of a single-channel image.
fn gaussian_blur(src: &[f32], w: usize, h: usize, sigma: f32) -> Vec<f32> {
    let radius = (sigma * 3.).ceil() as i32;
    let kernel: Vec<f32> = (-radius..=radius).map(|i| (-(i * i) as f32 / (2. * sigma * sigma)).exp()).collect();
    let sum: f32 = kernel.iter().sum();
    let kernel: Vec<f32> = kernel.iter().map(|k| k / sum).collect();
    let mut tmp = vec![0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let mut acc = 0.;
            for (k, kv) in kernel.iter().enumerate() {
                let sx = x as i32 + k as i32 - radius;
                if sx >= 0 && (sx as usize) < w {
                    acc += src[y * w + sx as usize] * kv;
                }
            }
            tmp[y * w + x] = acc;
        }
    }
    let mut out = vec![0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let mut acc = 0.;
            for (k, kv) in kernel.iter().enumerate() {
                let sy = y as i32 + k as i32 - radius;
                if sy >= 0 && (sy as usize) < h {
                    acc += tmp[sy as usize * w + x] * kv;
                }
            }
            out[y * w + x] = acc;
        }
    }
    out
}

/// `text` drawn as a frosted smudge. Inherits the surrounding text style and
/// takes the same width as the plain text would, so layout doesn't shift
/// when the mode is toggled.
pub fn redacted(text: impl Into<SharedString>) -> AnyElement {
    let text: SharedString = text.into();
    let for_paint = text.clone();
    div()
        .relative()
        .whitespace_nowrap()
        // Invisible copy in normal flow, to reserve the text's size.
        .child(div().opacity(0.).child(text))
        .child(
            canvas(
                move |_bounds, window, _cx| {
                    let style = SmudgeStyle::from_window(window);
                    // Painted at an offset, so the blur can bleed freely.
                    let pad = (style.sigma() * 3.).ceil() as u32;
                    (smudge_for(&style.key(&for_paint, pad, pad)), style.scale)
                },
                |bounds, (smudge, scale), window, _cx| {
                    let (pad_x, pad_y) = (smudge.pad_x as f32 / scale, smudge.pad_y as f32 / scale);
                    let img_bounds = Bounds::new(
                        bounds.origin - point(px(pad_x), px(pad_y)),
                        size(px(smudge.width as f32 / scale), px(smudge.height as f32 / scale)),
                    );
                    let _ = window.paint_image(img_bounds, img_bounds, Corners::default(), smudge.render_image(), 0, false);
                },
            )
            .absolute()
            .inset_0(),
        )
        .into_any_element()
}

/// Replace every Teams mention (`<span itemtype="http://schema.skype.com/Mention" …>Name</span>`)
/// in a message body with an inline image of the smudged name.
pub fn redact_mentions(html: &str, style: &SmudgeStyle) -> String {
    const MENTION: &str = "schema.skype.com/Mention";
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = rest.find("<span") {
        let Some(tag_end) = rest[start..].find('>') else { break };
        let tag = &rest[start..start + tag_end + 1];
        let after = &rest[start + tag_end + 1..];
        let close = after.find("</span>");
        match close {
            Some(close) if tag.contains(MENTION) => {
                let name = crate::util::html_to_text(&after[..close]);
                out.push_str(&rest[..start]);
                out.push_str(&mention_img(name.trim(), style));
                rest = &after[close + "</span>".len()..];
            }
            _ => {
                out.push_str(&rest[..start + tag_end + 1]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// An `<img>` tag for the smudge of `name`, sized in logical pixels so the
/// line lays out as it would with the text.
fn mention_img(name: &str, style: &SmudgeStyle) -> String {
    // Inline, the image *is* the layout box: keep it the line's height and
    // only a little wider than the text, so the line doesn't grow and word
    // gaps stay word-sized. The blur is clipped at the box; the tails are
    // faint enough that this doesn't show.
    let key = style.key(name, style.sigma().ceil() as u32, 0);
    let smudge = smudge_for(&key);
    let url = format!("{URL_ORIGIN}{:016x}.png", key.hash64());
    with_registry(|r| {
        r.by_url.entry(url.clone()).or_insert(key);
    });
    let w = smudge.width as f32 / style.scale;
    let h = smudge.height as f32 / style.scale;
    // Wrapped in a span: the HTML view lays out an <img> that is a direct
    // child of a block (<p>, <div>) as a block of its own, but one inside an
    // inline element flows with the text.
    format!(r#"<span><img src="{url}" width="{w:.1}" height="{h:.1}" alt=""></span>"#)
}

/// PNG bytes for a smudge URL handed out by [`redact_mentions`].
fn png_for_url(url: &str) -> Option<Vec<u8>> {
    let key = with_registry(|r| r.by_url.get(url).cloned())?;
    Some(smudge_for(&key).png())
}

/// The app's HTTP client, answering smudge URLs from the cache and passing
/// everything else through.
pub struct SmudgeHttp {
    inner: Arc<dyn HttpClient>,
}

impl SmudgeHttp {
    pub fn wrap(inner: Arc<dyn HttpClient>) -> Self {
        Self { inner }
    }
}

impl HttpClient for SmudgeHttp {
    fn user_agent(&self) -> Option<&HeaderValue> {
        self.inner.user_agent()
    }

    fn proxy(&self) -> Option<&Url> {
        self.inner.proxy()
    }

    fn send(&self, req: Request<AsyncBody>) -> BoxFuture<'static, anyhow::Result<Response<AsyncBody>>> {
        let uri = req.uri().to_string();
        if !uri.starts_with(URL_ORIGIN) {
            return self.inner.send(req);
        }
        let png = png_for_url(&uri);
        Box::pin(async move {
            let Some(png) = png else {
                anyhow::bail!("no smudge registered for {uri}; the message that embedded it was rendered before the cache was reset");
            };
            Ok(Response::builder().status(200).header("content-type", "image/png").body(AsyncBody::from(png))?)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn style() -> SmudgeStyle {
        SmudgeStyle {
            family: String::new(),
            weight: 400,
            italic: false,
            font_size: 14.,
            line_height: 20.,
            color: Rgba { r: 1., g: 1., b: 1., a: 1. },
            scale: 1.,
        }
    }

    #[test]
    fn mentions_become_images_and_are_served() {
        let html = r#"<p>hi <span itemtype="http://schema.skype.com/Mention" itemscope="" itemid="0">Julian Ashford</span>, and <span class="x">not a mention</span></p>"#;
        let out = redact_mentions(html, &style());
        assert!(!out.contains("Julian"), "{out}");
        assert!(out.contains("<span><img src=\"https://smudge.invalid/"), "{out}");
        assert!(out.contains("<span class=\"x\">not a mention</span>"), "{out}");
        let path = out.split("src=\"").nth(1).unwrap().split('"').next().unwrap();
        let png = png_for_url(path).expect("served");
        assert_eq!(&png[1..4], b"PNG");
    }

    #[test]
    fn smudge_has_ink_and_blur_margin() {
        let s = smudge_for(&style().key("Julian Ashford", 8, 8));
        assert_eq!((s.pad_x, s.pad_y), (8, 8));
        assert_eq!(s.height, 20 + 16);
        assert!(s.width > 16 + 40, "width {}", s.width);
        let max_alpha = s.rgba.pixels().map(|p| p.0[3]).max().unwrap_or(0);
        assert!(max_alpha > 60, "max alpha {max_alpha}");
        // Nothing solid: the darkest pixel is still translucent.
        assert!(max_alpha < 250, "max alpha {max_alpha}");
    }
}

