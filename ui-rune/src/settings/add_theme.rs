//! The Add theme dialog, as the GPUI app's (`render_add_theme_dialog` and
//! what it calls in `src/ui/settings.rs`): VS Code theme files brought
//! in, up to 40 a pick, or an extension found on Open VSX with
//! every theme it ships, read by
//! `teams_model::theme::vscode` as the GPUI app reads them. Added themes
//! go with the preferences, kept as they are (`Teams::prefs_keep`), and the
//! first of each appearance is taken for it, so System can use both.

use rune::{El, FileDialogFilesResult, FileDialogOptions, ScrollSpec, Tx, col, row, text};
use anomaly_rune_ui::{Button, ButtonSize};
use rune_kit::{ListRow, TextInput};
use teams_core::openvsx::Extension;
use teams_model::theme::ImportedTheme;
use teams_model::theme::vscode::{themes_from_file, themes_from_vsix};

use super::Keep;
use anomaly_rune_ui::{ModalPanel, ModalWidth, field_error};
use crate::icons;
use crate::layers::Layer;
use crate::look::Look;
use crate::state::Teams;

/// The most themes kept at once (the GPUI app's).
const MOST_THEMES: usize = 100;
/// A theme file's largest (`themes_from_file` refuses more, once read).
const LARGEST_FILE: u64 = 1024 * 1024;
/// The most theme files one pick brings in (the GPUI app's).
const MOST_FILES: usize = 40;

/// The dialog while open.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AddThemeDialog {
    /// A picked file is being read.
    pub importing: bool,
    /// The extension being added (`namespace/name`).
    pub installing: Option<String>,
    /// What the last import or install said: done, or why not.
    pub message: Option<Result<String, String>>,
}

/// Where the Open VSX search stands.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum ThemeSearch {
    #[default]
    Idle,
    Loading,
    Ready(Vec<Extension>),
    Error(String),
}

impl Teams {
    /// "Add theme".
    pub fn open_add_theme(&mut self) {
        self.ui.layers.add_theme_dialog = Some(AddThemeDialog::default());
    }

    fn add_theme_dialog(&mut self) -> Option<&mut AddThemeDialog> {
        self.ui.layers.add_theme_dialog.as_mut()
    }

    /// "Import VS Code theme": the file picker, several files at once (the
    /// GPUI app's `import_theme_files`), each read as a theme.
    pub fn import_theme_file(&mut self, tx: &mut Tx) {
        let Some(d) = self.add_theme_dialog() else { return };
        if d.importing {
            return;
        }
        d.importing = true;
        d.message = None;
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() {
            return crate::web::Pick::Themes.open(self);
        }
        let options = FileDialogOptions { title: "Open File".into(), ..Default::default() }.confirm_label("Import");
        tx.open_files(options, |s: &mut Teams, picked, _| s.on_theme_files_picked(picked));
    }

    /// The picker's answer: up to 40 files, each read, at most 1 MB, and
    /// every theme added at once; or why not, the first that failed named
    /// and the saved themes unchanged.
    pub fn on_theme_files_picked(&mut self, picked: FileDialogFilesResult) {
        if let Some(d) = self.add_theme_dialog() {
            d.importing = false;
        }
        let paths = match picked {
            Ok(Some(paths)) if !paths.is_empty() => paths,
            Ok(_) => return,
            Err(e) => return self.theme_message(Err(format!("The file picker didn't open ({e}), so nothing was imported. Your saved themes are unchanged."))),
        };
        if paths.len() > MOST_FILES {
            return self.theme_message(Err(format!("Import up to {MOST_FILES} theme files at a time.")));
        }
        let themes: Result<Vec<ImportedTheme>, String> = paths
            .iter()
            .map(|path| {
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("theme.json").to_owned();
                if std::fs::metadata(path).is_ok_and(|m| m.len() > LARGEST_FILE) {
                    return Err("Theme files must be smaller than 1 MB. Export just the color theme and try again.".to_owned());
                }
                std::fs::read_to_string(path)
                    .map_err(|_| format!("{name} could not be read. Select the file again. Your saved themes are unchanged."))
                    .and_then(|text| themes_from_file(&text, &name).map_err(|e| format!("{name}: {e}")))
            })
            .collect();
        match themes {
            Ok(themes) => self.install_themes(themes),
            Err(e) => self.theme_message(Err(e)),
        }
    }

    /// The Open VSX search for the field's text.
    pub fn search_themes(&mut self) {
        let query = self.ui.settings.theme_search.text.trim().to_owned();
        if query.is_empty() {
            return;
        }
        if let Some(d) = self.add_theme_dialog() {
            d.message = None;
        }
        self.ui.settings.vsx_asked.clone_from(&query);
        let sent = query.clone();
        let asked = self.svc.spawn(move |_| async move { teams_core::openvsx::search(&sent).await }, move |s: &mut Teams, result, _| s.on_theme_search(&query, result));
        self.ui.settings.vsx = if asked {
            ThemeSearch::Loading
        } else {
            ThemeSearch::Error("This window is offline, so Open VSX wasn't searched. A theme file can be imported instead.".into())
        };
    }

    /// Open VSX's answer for `query`.
    pub fn on_theme_search(&mut self, query: &str, result: anyhow::Result<Vec<Extension>>) -> bool {
        // (Another was asked for since.)
        if query != self.ui.settings.vsx_asked {
            return false;
        }
        self.ui.settings.vsx = match result {
            Ok(list) => ThemeSearch::Ready(list),
            Err(e) => ThemeSearch::Error(format!("{e:#}")),
        };
        true
    }

    /// An extension's Add: its archive fetched and every theme in it read.
    pub fn install_extension(&mut self, ext: Extension) {
        let key = format!("{}/{}", ext.namespace, ext.name);
        let Some(d) = self.add_theme_dialog() else { return };
        if d.installing.is_some() {
            return;
        }
        d.installing = Some(key.clone());
        d.message = None;
        log::info!("theme: installing {key} from {}", ext.download_url);
        let done_key = key.clone();
        let asked = self.svc.spawn(
            move |_| async move {
                let bytes = teams_core::openvsx::download(&ext).await.map_err(|e| format!("{e:#}"))?;
                themes_from_vsix(&bytes).map_err(|e| format!("{e} No themes were installed. Try importing a complete theme JSON file instead."))
            },
            move |s: &mut Teams, result, _| s.on_theme_extension(&done_key, result),
        );
        if !asked {
            self.on_theme_extension(&key, Err("This window is offline, so the extension wasn't fetched. A theme file can be imported instead.".into()));
        }
    }

    /// An extension's themes, or why there are none.
    pub fn on_theme_extension(&mut self, key: &str, result: Result<Vec<ImportedTheme>, String>) -> bool {
        if let Some(d) = self.add_theme_dialog()
            && d.installing.as_deref() == Some(key)
        {
            d.installing = None;
        }
        match result {
            Ok(themes) => {
                log::info!("theme: {key} gave {} theme(s)", themes.len());
                self.install_themes(themes);
            }
            Err(e) => {
                log::warn!("theme: installing {key} failed: {e}");
                self.theme_message(Err(e));
            }
        }
        true
    }

    /// Keep `themes`, taking one of each appearance for it so System can
    /// use both at once (as Nimbus does on install), and close the dialog;
    /// past the most kept, none is, and the dialog says so.
    pub fn install_themes(&mut self, themes: Vec<ImportedTheme>) {
        if themes.is_empty() {
            return;
        }
        if self.m.read().prefs.imported_themes.len() + themes.len() > MOST_THEMES {
            return self.theme_message(Err(format!(
                "These themes could not be saved. Up to {MOST_THEMES} saved themes are supported. Remove an unused theme and try again. Existing themes are unchanged."
            )));
        }
        for dark in [false, true] {
            if let Some(t) = themes.iter().find(|t| t.dark == dark) {
                let slot = if dark { &mut self.m.write().prefs.dark_theme } else { &mut self.m.write().prefs.light_theme };
                *slot = Some(t.id.clone());
            }
        }
        self.m.write().prefs.imported_themes.extend(themes);
        self.prefs_changed();
        self.close_layer(Layer::AddThemeDialog);
    }

    /// Forget imported theme `id`; an appearance drawing with it goes back
    /// to the app's own palette.
    pub fn remove_imported_theme(&mut self, id: &str) {
        {
            let p = &mut self.m.write().prefs;
            p.imported_themes.retain(|t| t.id != id);
            for slot in [&mut p.light_theme, &mut p.dark_theme] {
                if slot.as_deref() == Some(id) {
                    *slot = None;
                }
            }
        }
        self.prefs_changed();
    }

    /// What the dialog says of an import, or the notice when it has closed.
    fn theme_message(&mut self, message: Result<String, String>) {
        match self.add_theme_dialog() {
            Some(d) => d.message = Some(message),
            None => match message {
                Ok(words) => self.notify(words),
                Err(words) => self.notify_private(words, HIDDEN_IMPORT_ERROR),
            },
        }
    }
}

/// A kit button with its glyph, dimmed and pressing nothing while
/// `busy`.
fn button(glyph: &'static rune::Icon, label: &str, busy: bool) -> Button {
    Button::new(label).icon(glyph).disabled(busy)
}

const HIDDEN_IMPORT_ERROR: &str = "Could not import the theme. Details hidden in streamer mode.";

/// Anomaly form for local theme files and Open VSX community themes.
pub fn view(s: &Teams, d: &AddThemeDialog) -> El {
    let t = Look::current();
    let k = &t.kit;
    let c = &k.c;
    let saved = match s.prefs_keep() {
        Keep::Saved => "Import a VS Code theme or find one on Open VSX. Themes are saved with your preferences.",
        Keep::ThisWindow(_) => "Import a VS Code theme or find one on Open VSX. Themes added here last as long as this window: it doesn't save preferences.",
    };
    let import = button(&icons::UPLOAD, if d.importing { "Importing…" } else { "Import VS Code theme" }, d.importing)
        .on_press(|s: &mut Teams, tx: &mut Tx| s.import_theme_file(tx))
        .build(t.paint())
        .key("import-theme");
    let files = anomaly_rune_ui::SettingsRow::new("theme-files", "Theme files")
        .description("VS Code JSON or JSONC, up to 1 MB, one file at a time.")
        .control(import)
        .build(t.paint());
    let message = match &d.message {
        Some(Ok(words)) => text(words).key("add-theme-message").font(k.ty.ui).color(c.text_muted).wrap().w_full(),
        Some(Err(_)) if t.streamer => field_error(t.paint(), "add-theme-message", Some(HIDDEN_IMPORT_ERROR)),
        other => field_error(t.paint(), "add-theme-message", other.as_ref().and_then(|result| result.as_ref().err()).map(String::as_str)),
    };
    let status = |key: &str, words: &str, color: rune::Color| col().key(key).py(6.0).child(text(words).font(k.ty.ui).color(color).wrap().w_full());
    let results: Vec<El> = match &s.ui.settings.vsx {
        ThemeSearch::Idle => Vec::new(),
        ThemeSearch::Loading => vec![status("vsx-loading", "Searching Open VSX…", c.text_faint)],
        ThemeSearch::Error(e) => vec![field_error(t.paint(), "vsx-error", Some(if t.streamer { "Theme search failed. Try again." } else { e }))],
        ThemeSearch::Ready(list) if list.is_empty() => vec![anomaly_rune_ui::EmptyState::new("vsx-none", k.glyph.search, "No theme extensions match that.").build(t.paint())],
        ThemeSearch::Ready(list) => list.iter().map(|ext| extension_row(&t, d, ext)).collect(),
    };
    let field = TextInput::new(&s.ui.settings.theme_search)
        .leading_icon(k.glyph.search)
        .placeholder("Search Open VSX themes")
        .width(None)
        .large()
        .on_edit(|s: &mut Teams| &mut s.ui.settings.theme_search)
        // Escape goes up the window's chain (closing the dialog), as the
        // other dialogs' fields hand it.
        .on_key(|s: &mut Teams, ev: &rune::KeyEvent, tx: &mut Tx| ev.key == rune::Key::Escape && s.escape(tx))
        .on_submit(|s: &mut Teams, _: &mut Tx| s.search_themes())
        .build(k)
        .key("vsx-field")
        .grow(1.0)
        .min_w(0.0);
    let search = button(&icons::SEARCH, "Search", false).on_press(|s: &mut Teams| s.search_themes()).build(t.paint()).key("vsx-search");
    let community = col()
        .w_full()
        .gap(8.0)
        .child(rune_kit::Divider::horizontal().build(k).mb(6.0))
        .child(text("Community themes").font(k.ty.ui_medium).color(c.text_base))
        .child(text("Find VS Code color themes on open-vsx.org and add every variant an extension ships.").font(k.ty.caption()).color(c.text_muted).wrap().w_full())
        .child(row().w_full().gap(8.0).items_center().child(field).child(search))
        .child(crate::scrollbar::watch(s, crate::scrollbar::Surface::Plain(crate::scrollbar::Plain::Themes), col().key("vsx-results").role("list").label("Community themes").w_full().max_h(260.0).gap(4.0).scroll(ScrollSpec { stick_bottom: false }).children(results)));
    let panel = ModalPanel::new("add-theme-dialog", "Add theme", ModalWidth::Medium)
        .description(saved).body(col().w_full().child(files).child(message)).body(community);
    crate::chrome::form(&t, "add-theme", panel)
}

/// One of Open VSX's extensions, with its Add.
fn extension_row(t: &Look, d: &AddThemeDialog, ext: &Extension) -> El {
    let k = &t.kit;
    let key = format!("{}/{}", ext.namespace, ext.name);
    let busy = d.installing.as_deref() == Some(key.as_str());
    let title = if ext.display_name.is_empty() { ext.name.clone() } else { ext.display_name.clone() };
    let mut details = format!("{key} · {} downloads", ext.downloads);
    if !ext.description.is_empty() {
        details.push('\n');
        details.push_str(&ext.description);
    }
    let pick = ext.clone();
    let add = Button::new(if busy { "Adding…" } else { "Add" })
        .icon(&icons::PLUS)
        .size(ButtonSize::Small)
        .disabled(busy)
        .on_press(move |s: &mut Teams| s.install_extension(pick.clone()))
        .build(t.paint())
        .key(format!("vsx-add-{key}"));
    ListRow::new(title).key(format!("vsx-{key}")).description(details).trailing(add).build(k)
}
