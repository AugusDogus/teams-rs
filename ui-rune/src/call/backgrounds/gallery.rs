use std::path::{Path, PathBuf};

use anyhow::Context as _;
use rune::{El, SurfaceFit, Tx, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, IconButton};
use teams_model::call::Background;

use crate::icons;
use crate::look::{self, Look};
use crate::media::{Pic, Region};
use crate::state::Teams;

pub(crate) fn pictures_dir() -> PathBuf {
    teams_core::store::data_root().join("backgrounds")
}

/// Save a validated picture under its own name, reusing a byte-identical copy.
pub(crate) fn keep_picture(source: &Path, dir: &Path) -> anyhow::Result<PathBuf> {
    use std::io::Write as _;

    let bytes = std::fs::read(source).context("read the background picture")?;
    let format = image::guess_format(&bytes).context("identify the background picture")?;
    anyhow::ensure!(matches!(format, image::ImageFormat::Png | image::ImageFormat::Jpeg), "choose a PNG or JPEG picture");
    image::ImageReader::with_format(std::io::Cursor::new(&bytes), format).into_dimensions().context("read the background dimensions")?;
    std::fs::create_dir_all(dir).context("create the backgrounds folder")?;
    let stem = source.file_stem().and_then(|name| name.to_str()).unwrap_or("Background");
    let extension = format.extensions_str()[0];
    for index in 1..1000 {
        let name = if index == 1 { format!("{stem}.{extension}") } else { format!("{stem}-{index}.{extension}") };
        let target = dir.join(name);
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&target) {
            Ok(mut file) => {
                if let Err(error) = file.write_all(&bytes) {
                    #[cfg(not(target_arch = "wasm32"))]
                    drop(file);
                    if let Err(cleanup) = std::fs::remove_file(&target) {
                        log::warn!("Could not remove partial background picture: {cleanup}");
                    }
                    return Err(error).context("save the background picture");
                }
                return Ok(target);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                if std::fs::read(&target).is_ok_and(|saved| saved == bytes) {
                    return Ok(target);
                }
            }
            Err(error) => return Err(error).context("open a file in the backgrounds folder"),
        }
    }
    anyhow::bail!("the backgrounds folder already has 999 pictures named {stem}")
}

impl Teams {
    pub(crate) fn background_pictures(&self) -> Vec<PathBuf> {
        let model = self.m.read();
        let mut pictures = model.prefs.camera_pictures.clone();
        if let Background::Image(path) = &model.prefs.camera_background
            && !pictures.contains(path)
        {
            pictures.push(path.clone());
        }
        pictures
    }

    fn remove_background_picture(&mut self, picture: &Path) {
        let path = picture.to_path_buf();
        if self.camera_background() == Background::Image(path.clone()) {
            self.set_camera_background(Background::Blur);
            if self.camera_background() == Background::Image(path.clone()) {
                return;
            }
        }
        #[cfg(target_arch = "wasm32")]
        self.ui.web.backgrounds.remove(picture);
        self.m.write().prefs.camera_pictures.retain(|entry| *entry != path);
        if self.svc.live() && teams_core::store::persists() && picture.parent() == Some(pictures_dir().as_path())
            && let Err(error) = std::fs::remove_file(picture)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            self.notify_private(format!("The background was removed from the gallery. Its copy could not be deleted ({error})."),
                "The background was removed from the gallery. Its local copy could not be deleted.");
        }
        self.prefs_changed();
    }
}

pub(crate) fn picture_label(background: &Background, index: usize, t: &Look) -> String {
    if t.streamer { format!("Picture {}", index + 1) } else { background.label() }
}

pub(crate) fn gallery(s: &Teams, prefix: &'static str, width: f32, t: &Look) -> El {
    let current = s.camera_background();
    let height = (width * 9.0 / 16.0).round();
    let role = if prefix == "call-video-bg" { "menuitem" } else { "button" };
    let tile = |key: String, label: String, selected: Option<bool>, face: El| {
        let button = Button::new(label).variant(ButtonVariant::Outline).press_on_return(true)
            .label_with(move |_, _| face);
        let button = if let Some(on) = selected { button.pressed(on) } else { button };
        let tile = button.build(&t.kit).key(key).role(role).size(width, height).px(0.0).radius(8.0).clip_rounded(8.0);
        if selected == Some(true) { tile.border(2.0, t.accent) } else { tile }
    };
    let symbol = |glyph, word| {
        col().center().h_full().w_full().gap(2.0)
            .child(icon(glyph, 14.0).color(t.secondary)).child(text(word).font(look::META).color(t.text))
    };
    let pictures = s.background_pictures();
    let region = Region::CameraBackgrounds(s.m.win());
    // Adding or removing a picture remounts the set. A preview change
    // keeps it mounted, including while the other window trims the cache.
    let mut gallery = row().key(format!("{prefix}-pictures-{}", pictures.len())).w_full().flex_wrap().gap(6.0)
        .on_mount(move |s: &mut Teams, _| {
            let pics: Vec<_> = s.background_pictures().iter().map(|path| Pic::Local(path.to_string_lossy().into_owned())).collect();
            for pic in &pics {
                s.want_picture(pic);
            }
            s.m.write_here().media.show(region, pics);
        })
        .on_unmount(move |s: &mut Teams, _| s.m.write_here().media.show(region, Vec::new()))
        .child(tile(format!("{prefix}-"), "None".into(), Some(current == Background::Off), symbol(&icons::BAN, "None"))
            .on_press(|s: &mut Teams| s.set_camera_background(Background::Off)))
        .child(tile(format!("{prefix}-blur"), "Blur".into(), Some(current == Background::Blur), symbol(&icons::DROPLET, "Blur"))
            .on_press(|s: &mut Teams| s.set_camera_background(Background::Blur)));
    for (index, path) in pictures.into_iter().enumerate() {
        let background = Background::Image(path.clone());
        let label = picture_label(&background, index, t);
        let pic = Pic::Local(path.to_string_lossy().into_owned());
        let picture = s.m.read().media.picture(&pic);
        let face = match picture.as_ref().and_then(|p| t.picture_pixels(p)) {
            Some(pixels) => el().w_full().h_full().pixels_fit(pixels, SurfaceFit::Fill).blur(t.picture_blur()).inert(),
            None => col().center().w_full().h_full().child(text(&label).font(look::META).color(t.text).truncate()),
        };
        let on = current == background;
        let pick = tile(format!("{prefix}-picture-{index}"), label.clone(), Some(on), face)
            .on_press(move |s: &mut Teams| s.set_camera_background(background.clone()));
        let remove = format!("Remove {label}");
        let remove = IconButton::new(t.kit.glyph.close).label(&remove).help(&remove)
            .on_press(move |s: &mut Teams| s.remove_background_picture(&path)).build(&t.kit)
            .key(format!("{prefix}-remove-{index}")).pin(None, Some(2.0), Some(2.0), None).size(18.0, 18.0);
        gallery = gallery.child(el().key(format!("{prefix}-asset-{index}")).size(width, height).child(pick).child(remove));
    }
    let add = tile(format!("{prefix}-pick"), "Add picture".into(), None, symbol(&icons::PLUS, "Add"))
        .on_press(|s: &mut Teams, tx: &mut Tx| s.choose_background_entry(Some("pick".into()), tx));
    col().key(format!("{prefix}-gallery")).w_full().child(gallery.child(add))
}
