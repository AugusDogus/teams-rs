//! Streamer mode: people's names are scrambled and drawn blurred, as if
//! behind frosted glass, so a screen recording doesn't leak who you talk to.
//! Profile pictures are blurred too. The blur radii follow Tailwind's
//! `blur-xs` (4 px) for text and `blur-sm` (8 px) for pictures.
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

/// CSS `blur(4px)` (Tailwind `blur-xs`): the Gaussian sigma for text, in
/// CSS px (scaled to device pixels by the window's scale factor).
const TEXT_BLUR_PX: f32 = 4.0;
/// CSS `blur(8px)` (Tailwind `blur-sm`) for profile pictures.
const AVATAR_BLUR_PX: f32 = 8.0;
/// Blurring spreads the ink thin; a touch of gain keeps the smudge visible
/// on dark backgrounds without turning it into a solid blob.
const ALPHA_GAIN: f32 = 1.3;
/// Logical-pixel margin a chrome smudge needs around its text for the blur
/// (3 sigma) to finish fading before anything clips it.
const CHROME_PAD: f32 = TEXT_BLUR_PX * 3.;

/// A stand-in name with the same shape as `name` (word lengths, case,
/// punctuation) but different letters, fixed per name so the same person
/// always scrambles the same way. "Augie Luebbers" → "Ulbrk Dlkppkzh"-ish.
pub fn scramble(name: &str) -> String {
    let mut state = name
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3))
        | 1;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    name.chars()
        .map(|c| match c {
            'a'..='z' => (b'a' + (next() % 26) as u8) as char,
            'A'..='Z' => (b'A' + (next() % 26) as u8) as char,
            '0'..='9' => (b'0' + (next() % 10) as u8) as char,
            c if c.is_alphabetic() => (b'a' + (next() % 26) as u8) as char,
            c => c,
        })
        .collect()
}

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
        TEXT_BLUR_PX * self.scale
    }

    /// Key for a smudge with `pad_x`/`pad_y` device pixels of margin around
    /// the text box for the blur to bleed into, and `feather_x`/`feather_y`
    /// pixels over which the edges fade out (for boxes too small to hold
    /// the whole blur, so it never ends in a hard line).
    fn key(&self, text: &str, pad: (u32, u32), feather: (u32, u32)) -> Key {
        Key {
            text: text.to_string(),
            pad_x: pad.0,
            pad_y: pad.1,
            feather_x: feather.0,
            feather_y: feather.1,
            max_width: 0,
            sigma_c: (self.sigma() * 100.).round() as u32,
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
    feather_x: u32,
    feather_y: u32,
    /// Widest the image may be (device px), 0 for no limit. A name that
    /// doesn't fit is cut there and fades out over its last 3 sigma, the
    /// streamer-mode stand-in for an ellipsis.
    max_width: u32,
    sigma_c: u32,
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
    let sigma = (key.sigma_c as f32 / 100.).max(0.5);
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
    let full_width = text_w + 2 * pad_x;
    let width = if key.max_width > 0 { full_width.min(key.max_width) } else { full_width };
    let fade_right = if width < full_width { (sigma * 3.).ceil() } else { 0. };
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
        let (x, y) = ((i as u32 % width) as f32, (i as u32 / width) as f32);
        let edge = edge_fade(x, width as f32, key.feather_x as f32)
            * edge_fade(y, height as f32, key.feather_y as f32)
            * right_fade(x, width as f32, fade_right);
        let alpha = (blurred[i] * ALPHA_GAIN).min(1.) * (a as f32 / 255.) * edge;
        *p = image::Rgba([r, g, b, (alpha * 255.).round() as u8]);
    }
    Smudge { pad_x, pad_y, width, height, rgba, png: OnceLock::new(), render: OnceLock::new() }
}

/// 0 at the edges rising smoothly to 1 `feather` px in; 1 everywhere when
/// `feather` is 0.
fn edge_fade(v: f32, extent: f32, feather: f32) -> f32 {
    if feather <= 0. {
        return 1.;
    }
    // Edge pixels are fully transparent; `feather` px in it is fully opaque.
    let d = v.min(extent - 1. - v).max(0.) / feather;
    let t = d.min(1.);
    t * t * (3. - 2. * t)
}

/// 1 until `fade` px before the right edge, then smoothly to 0 at the edge.
fn right_fade(x: f32, width: f32, fade: f32) -> f32 {
    if fade <= 0. {
        return 1.;
    }
    let t = ((width - 1. - x) / fade).clamp(0., 1.);
    t * t * (3. - 2. * t)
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
/// takes the same place in layout as the plain text would, so nothing shifts
/// when the mode is toggled.
///
/// The blur has to spill past the text box on every side. The element is
/// therefore a box `CHROME_PAD` larger than the text all round, pulled back
/// into place with negative margins so its layout footprint is unchanged,
/// and it clips its own overflow at the padded edges (room for the whole
/// blur; horizontally that is the parent's width plus the margin, so long
/// names still stop at about the row's edge). Parents must not clip it
/// themselves; see `AppRoot::name_clip`.
pub fn redacted(text: impl Into<SharedString>) -> AnyElement {
    let text: SharedString = scramble(&text.into()).into();
    let for_paint = text.clone();
    let pad = px(CHROME_PAD);
    div()
        .relative()
        .overflow_hidden()
        .whitespace_nowrap()
        .my(-pad)
        .py(pad)
        .mx(-pad)
        .px(pad)
        // Invisible copy in normal flow, to reserve the text's size.
        .child(div().opacity(0.).child(text))
        .child(
            canvas(
                move |bounds, window, _cx| {
                    let style = SmudgeStyle::from_window(window);
                    let pad = (style.sigma() * 3.).ceil() as u32;
                    let mut key = style.key(&for_paint, (pad, pad), (0, 0));
                    // The canvas is the padded box; a name wider than it
                    // would be cut at its edge, so fade it out there instead.
                    key.max_width = (f32::from(bounds.size.width) * style.scale).floor().max(1.) as u32;
                    (smudge_for(&key), style.scale)
                },
                |bounds, (smudge, scale), window, _cx| {
                    // The canvas covers the padded box; the image's own pad
                    // is the same distance in device pixels (rounded up).
                    let (pad_x, pad_y) = (smudge.pad_x as f32 / scale, smudge.pad_y as f32 / scale);
                    let origin = bounds.origin + point(px(CHROME_PAD - pad_x), px(CHROME_PAD - pad_y));
                    let img_bounds = Bounds::new(
                        origin,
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
/// in a message body with an inline image of the scrambled, smudged name.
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
    // gaps stay word-sized. The blur can't all fit, so the edges fade out
    // instead of being cut.
    let name = scramble(name);
    let pad_x = (style.sigma() * 1.5).ceil() as u32;
    let feather_y = (style.line_height * 0.3).ceil() as u32;
    let key = style.key(&name, (pad_x, 0), (pad_x, feather_y));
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

/// A profile picture blurred like CSS `blur(8px)` would at `display_px`
/// logical pixels wide, cached per picture.
pub fn blurred_avatar(picture: &Arc<gpui::Image>, display_px: f32) -> Option<Arc<RenderImage>> {
    // By `(picture id, width in tenths of a pixel)`.
    type Blurred = HashMap<(u64, u32), Arc<RenderImage>>;
    static CACHE: Mutex<Option<Blurred>> = Mutex::new(None);
    let key = (picture.id, (display_px * 10.).round() as u32);
    {
        let guard = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(hit) = guard.as_ref().and_then(|m| m.get(&key)) {
            return Some(hit.clone());
        }
    }
    let decoded = image::load_from_memory(&picture.bytes).ok()?.into_rgba8();
    let (w, h) = (decoded.width() as usize, decoded.height() as usize);
    if w == 0 || h == 0 {
        return None;
    }
    // The blur is specified at display size; scale it to the source.
    let sigma = AVATAR_BLUR_PX * (w as f32 / display_px.max(1.));
    let mut planes: Vec<Vec<f32>> = (0..4).map(|_| vec![0f32; w * h]).collect();
    for (i, p) in decoded.pixels().enumerate() {
        let a = p.0[3] as f32 / 255.;
        // Premultiplied so transparent pixels don't bleed their colour.
        planes[0][i] = p.0[0] as f32 / 255. * a;
        planes[1][i] = p.0[1] as f32 / 255. * a;
        planes[2][i] = p.0[2] as f32 / 255. * a;
        planes[3][i] = a;
    }
    let planes: Vec<Vec<f32>> = planes.iter().map(|pl| gaussian_blur(pl, w, h, sigma)).collect();
    let mut bgra = RgbaImage::new(w as u32, h as u32);
    for (i, px) in bgra.pixels_mut().enumerate() {
        let a = planes[3][i];
        let un = |v: f32| if a > 0. { ((v / a).clamp(0., 1.) * 255.).round() as u8 } else { 0 };
        // RenderImage wants BGRA with straight alpha.
        *px = image::Rgba([un(planes[2][i]), un(planes[1][i]), un(planes[0][i]), (a * 255.).round() as u8]);
    }
    let out = Arc::new(RenderImage::new(vec![Frame::new(bgra)]));
    let mut guard = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    if map.len() >= 512 {
        map.clear();
    }
    map.insert(key, out.clone());
    Some(out)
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
    fn scrambles_keep_shape_and_are_stable() {
        let a = scramble("Augie Luebbers");
        assert_eq!(a, scramble("Augie Luebbers"));
        assert_ne!(a, "Augie Luebbers");
        assert_eq!(a.len(), "Augie Luebbers".len());
        assert_eq!(a.chars().nth(5), Some(' '));
        assert!(a.chars().next().unwrap().is_ascii_uppercase());
        assert!(a.chars().nth(1).unwrap().is_ascii_lowercase());
        assert_ne!(scramble("Julian Ashford"), scramble("Julian Ostrosky"));
        assert_eq!(scramble("J. (You)").matches(['.', '(', ')']).count(), 3);
    }

    #[test]
    fn feathered_edges_fade_to_nothing() {
        assert_eq!(edge_fade(0., 20., 4.), 0.);
        assert_eq!(edge_fade(10., 20., 4.), 1.);
        assert_eq!(edge_fade(10., 20., 0.), 1.);
        let s = smudge_for(&style().key("Langford", (6, 0), (6, 6)));
        let top_row_max = (0..s.width).map(|x| s.rgba.get_pixel(x, 0).0[3]).max().unwrap();
        assert_eq!(top_row_max, 0, "top edge should be fully transparent");
    }

    #[test]
    fn overlong_names_fade_out_at_the_width_limit() {
        let mut key = style().key("Julian Ashford and a very long group chat name", (12, 12), (0, 0));
        let full = smudge_for(&key);
        key.max_width = 80;
        let cut = smudge_for(&key);
        assert!(full.width > 80 && cut.width == 80, "{} {}", full.width, cut.width);
        let last_col_max = (0..cut.height).map(|y| cut.rgba.get_pixel(cut.width - 1, y).0[3]).max().unwrap();
        assert_eq!(last_col_max, 0, "right edge should be fully transparent");
        let mid_col_max = (0..cut.height).map(|y| cut.rgba.get_pixel(40, y).0[3]).max().unwrap();
        assert!(mid_col_max > 20, "middle should still have ink: {mid_col_max}");
    }

    #[test]
    fn smudge_has_ink_and_blur_margin() {
        let s = smudge_for(&style().key("Julian Ashford", (8, 8), (0, 0)));
        assert_eq!((s.pad_x, s.pad_y), (8, 8));
        assert_eq!(s.height, 20 + 16);
        assert!(s.width > 16 + 40, "width {}", s.width);
        let max_alpha = s.rgba.pixels().map(|p| p.0[3]).max().unwrap_or(0);
        assert!(max_alpha > 60, "max alpha {max_alpha}");
        // Nothing solid: the darkest pixel is still translucent.
        assert!(max_alpha < 250, "max alpha {max_alpha}");
    }
}

