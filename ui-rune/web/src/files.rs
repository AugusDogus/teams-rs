//! The browser hands us bytes, never filesystem paths. Read them only after
//! a picker gesture and hand them straight to the corresponding Rune action.
use crate::{Pane, Teams, media::Pic};
use js_sys::{Array, Promise, Uint8Array};
use std::path::PathBuf;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::File;

#[wasm_bindgen(module = "/browser.js")]
extern "C" {
    #[wasm_bindgen(js_name = chooseFiles)]
    fn choose_files(accept: &str, multiple: bool) -> Promise;
}

pub enum Pick {
    Attach(Pane, String),
    Background,
    Themes,
    Emoji,
}

struct Selected {
    name: String,
    bytes: Vec<u8>,
}

impl Pick {
    pub fn open(self, state: &mut Teams) {
        let Some(handle) = state.ui.web.app.clone() else {
            return state.notify("The demo is still starting. Try choosing files again.");
        };
        let (accept, multiple) = match self {
            Pick::Attach(..) => ("", true),
            Pick::Background => ("image/jpeg,image/png", false),
            Pick::Themes => (".json,.jsonc", true),
            Pick::Emoji => ("image/png,image/jpeg,image/gif", false),
        };
        let selection = choose_files(accept, multiple);
        spawn_local(async move {
            let result = self.read(selection).await;
            handle.update(move |s, _| self.finish(s, result));
        });
    }

    async fn read(&self, selection: Promise) -> Result<Vec<Selected>, String> {
        let files = JsFuture::from(selection).await.map_err(|_| "The file picker could not open. Try selecting the file again.")?;
        let files = files.dyn_into::<Array>().map_err(|_| "The browser returned an invalid selection.")?;
        if files.length() > 40 {
            return Err("Choose up to 40 files at a time.".into());
        }
        // Bound the selection before copying any large buffers into Wasm.
        let mut remaining = 32.0 * 1024.0 * 1024.0;
        let mut selected = Vec::new();
        for file in files {
            let file = file.dyn_into::<File>().map_err(|_| "The browser returned an invalid file.")?;
            let name = file.name();
            if file.size() > remaining {
                return Err("Choose files totaling up to 32 MB for the demo.".into());
            }
            remaining -= file.size();
            if matches!(self, Pick::Themes) && file.size() > 1_048_576.0 {
                return Err("Choose a theme file up to 1 MB.".into());
            }
            if matches!(self, Pick::Emoji) && !(1.0..=teams_core::api::custom_emoji::MAX_BYTES as f64).contains(&file.size()) {
                return Err(teams_core::api::custom_emoji::SIZE_ERROR.into());
            }
            let data = JsFuture::from(file.array_buffer()).await.map_err(|_| format!("Could not read {name}. Choose the file again."))?;
            let bytes = Uint8Array::new(&data).to_vec();
            if matches!(self, Pick::Background | Pick::Emoji) {
                let image = image::ImageReader::new(std::io::Cursor::new(&bytes)).with_guessed_format().map_err(|e| e.to_string())?;
                let valid = match image.format() {
                    Some(image::ImageFormat::Jpeg | image::ImageFormat::Png) => true,
                    Some(image::ImageFormat::Gif) => matches!(self, Pick::Emoji),
                    _ => false,
                };
                if !valid || !image.into_dimensions().is_ok_and(|(w, h)| w > 0 && h > 0 && w <= 8192 && h <= 8192 && w * h <= 24_000_000) {
                    let formats = if matches!(self, Pick::Emoji) { "PNG, JPEG or GIF" } else { "PNG or JPEG" };
                    return Err(format!("Could not use {name}. Choose a {formats} image up to 24 megapixels."));
                }
            }
            selected.push(Selected { name, bytes });
        }
        Ok(selected)
    }

    fn finish(self, s: &mut Teams, result: Result<Vec<Selected>, String>) {
        if matches!(self, Pick::Themes) {
            let Some(dialog) = s.ui.layers.add_theme_dialog.as_mut() else { return };
            dialog.importing = false;
            let themes = result.and_then(|files| {
                files
                    .into_iter()
                    .map(|file| {
                        let text = std::str::from_utf8(&file.bytes).map_err(|_| format!("{} is not a UTF-8 theme file.", file.name))?;
                        teams_model::theme::vscode::themes_from_file(text, &file.name).map_err(|e| format!("{}: {e}", file.name))
                    })
                    .collect()
            });
            return match themes {
                Ok(themes) => s.install_themes(themes),
                Err(error) => dialog.message = Some(Err(error)),
            };
        }
        let mut files = match result {
            Ok(files) => files,
            Err(error) => return s.notify(error),
        };
        if let Pick::Attach(pane, conversation) = self {
            if files.is_empty() {
                return;
            }
            if s.open_id(pane).as_ref() != Some(&conversation) {
                return s.notify("The chat changed. Open the intended chat and attach the files again.");
            }
            return s.stage_selected(pane, files.into_iter().map(|f| (f.name, f.bytes)));
        }
        let Some(file) = files.pop() else { return };
        let path = PathBuf::from(uuid::Uuid::new_v4().to_string()).join(file.name);
        let pic = Pic::Local(path.to_string_lossy().into_owned());
        if matches!(self, Pick::Background) {
            s.ui.web.backgrounds.insert(path.clone(), file.bytes.clone());
            s.on_picture(&pic, Ok(Some(file.bytes)));
            s.on_background_picked(Ok(Some(path)));
        } else {
            s.ui.web.emoji = Some(file.bytes.clone());
            s.on_picture(&pic, Ok(Some(file.bytes)));
            s.on_emoji_picture_picked(Ok(Some(path)));
        }
    }
}

impl Teams {
    pub(super) fn keep_sample_file(&mut self, key: String, bytes: Vec<u8>) {
        let files = &mut self.ui.web.attachments;
        let mut size = files.iter().map(|(_, data)| data.len()).sum::<usize>() + bytes.len();
        files.push_back((key, bytes));
        while size > 64 * 1024 * 1024 || files.len() > 128 {
            let Some((_, oldest)) = files.pop_front() else { break };
            size -= oldest.len();
        }
    }

    fn sample_file(&self, url: &str) -> Option<&[u8]> {
        self.ui.web.attachments.iter().find(|(id, _)| id == url).map(|(_, bytes)| bytes.as_slice()).or_else(|| super::drive::sample_file(url))
    }

    pub(crate) fn preview_sample_file(&mut self, url: &str, kind: teams_model::preview::PreviewKind) {
        use crate::viewers::Fetched;
        let preview = match self.sample_file(url) {
            None => {
                self.m.write().previews.insert(url, crate::viewers::FilePreview::Unavailable("Attach the file again to preview it.".into()));
                return;
            }
            Some(bytes) if bytes.len() as u64 > kind.cap() => None,
            Some(bytes) if kind == teams_model::preview::PreviewKind::Sheet => Some(match teams_model::sheet::Workbook::parse(bytes.to_vec()) {
                Ok(book) => Fetched::Sheet(book),
                Err(e) => Fetched::Unreadable(format!("{e:#}")),
            }),
            Some(bytes) => {
                let (text, truncated) = teams_model::preview::text_of(bytes);
                Some(Fetched::Text { text, truncated })
            }
        };
        self.on_file_preview(url, Ok(preview));
    }

    pub(crate) fn download_shared_file(&mut self, file: &teams_core::util::FileCard) {
        if let Some(bytes) = self.sample_file(&file.url) {
            super::drive::download(&file.name, bytes);
        } else if file.url.starts_with("attachment:") {
            self.notify("This tab keeps the last 128 files up to 64 MB. Attach the file again to download it.");
        } else {
            self.notify("This attachment isn’t part of the sample drive.");
        }
    }

    pub(crate) fn save_demo_emoji(&mut self, name: String) {
        use teams_core::api::models::{EmojiCatalog, EmojiCategory, Emoticon};
        let Some(bytes) = self.ui.web.emoji.take() else { return };
        let document = uuid::Uuid::new_v4().to_string();
        let id = format!("{name};{document}");
        let mut emoticons = self.m.read().emoji.custom.clone();
        emoticons.push(Emoticon {
            id: id.clone(),
            description: name.clone(),
            shortcuts: vec![format!(":{name}:")],
            document_id: Some(document),
            ..Default::default()
        });
        self.on_picture(&Pic::CustomEmoji(id.clone()), Ok(Some(bytes)));
        let category = EmojiCategory { id: "customEmoji".into(), title: "Custom".into(), emoticons };
        self.on_custom_emoji_made(Ok((id, EmojiCatalog { categories: vec![category] })));
    }
}
