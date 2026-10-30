//! The Add theme dialog, as the GPUI app's (`render_add_theme_dialog` and
//! what it calls in `src/ui/settings.rs`): a VS Code theme file brought
//! in, one file a pick (rune's picker takes one; the GPUI app's up to 40),
//! or an extension found on Open VSX with every theme it ships, read by
//! `teams_model::theme::vscode` as the GPUI app reads them. Added themes
//! go with the preferences, kept as they are (`Teams::prefs_keep`), and the
//! first of each appearance is taken for it, so System can use both.

use rune::{Cursor, El, FileDialogOptions, FileDialogResult, ScrollSpec, TextStyle, Tx, col, el, icon, row, text, text_input};
use teams_core::openvsx::Extension;
use teams_model::theme::ImportedTheme;
use teams_model::theme::vscode::{themes_from_file, themes_from_vsix};

use super::Keep;
use crate::icons;
use crate::layers::Layer;
use crate::look::Look;
use crate::menu;
use crate::state::Teams;

/// The most themes kept at once (the GPUI app's).
const MOST_THEMES: usize = 100;
/// A theme file's largest (`themes_from_file` refuses more, once read).
const LARGEST_FILE: u64 = 1024 * 1024;

const TITLE: TextStyle = TextStyle::new(15.0, 600.0).lh(24.3);
const LINE: TextStyle = TextStyle::new(12.5, 400.0).lh(18.0);
const STRONG: TextStyle = TextStyle::new(13.0, 500.0).lh(21.0);
const SMALL: TextStyle = TextStyle::new(12.0, 400.0).lh(19.4);
const TINY: TextStyle = TextStyle::new(11.5, 400.0).lh(18.6);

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

    /// "Import VS Code theme": the file picker, its pick read as a theme.
    pub fn import_theme_file(&mut self, tx: &mut Tx) {
        let Some(d) = self.add_theme_dialog() else { return };
        if d.importing {
            return;
        }
        d.importing = true;
        d.message = None;
        let options = FileDialogOptions { title: "Import".into(), ..Default::default() };
        tx.open_file(options, |s: &mut Teams, result, _| s.on_theme_file_picked(result));
    }

    /// The picker's answer: the file read, at most 1 MB, and its theme
    /// added; or why not, the saved themes unchanged.
    pub fn on_theme_file_picked(&mut self, result: FileDialogResult) {
        if let Some(d) = self.add_theme_dialog() {
            d.importing = false;
        }
        let path = match result {
            Ok(Some(path)) => path,
            Ok(None) => return,
            Err(e) => return self.theme_message(Err(format!("The file picker didn't open ({e}), so nothing was imported. Your saved themes are unchanged."))),
        };
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("theme.json").to_owned();
        if std::fs::metadata(&path).is_ok_and(|m| m.len() > LARGEST_FILE) {
            return self.theme_message(Err("Theme files must be smaller than 1 MB. Export just the color theme and try again.".into()));
        }
        let theme = std::fs::read_to_string(&path)
            .map_err(|_| format!("{name} could not be read. Select the file again. Your saved themes are unchanged."))
            .and_then(|text| themes_from_file(&text, &name).map_err(|e| format!("{name}: {e}")));
        match theme {
            Ok(theme) => self.install_themes(vec![theme]),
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
        let asked = self.svc.spawn(move |_| async move { teams_core::openvsx::search(&query).await }, |s: &mut Teams, result, _| s.on_theme_search(result));
        self.ui.settings.vsx = if asked {
            ThemeSearch::Loading
        } else {
            ThemeSearch::Error("This window is offline, so Open VSX wasn't searched. A theme file can be imported instead.".into())
        };
    }

    /// Open VSX's answer.
    pub fn on_theme_search(&mut self, result: anyhow::Result<Vec<Extension>>) -> bool {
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
            None => {
                let (Ok(words) | Err(words)) = message;
                self.notify(words);
            }
        }
    }
}

/// A bordered button with its glyph.
fn button(t: &Look, key: &str, glyph: &'static rune::Icon, label: &str, busy: bool) -> El {
    let b = row()
        .key(key)
        .role("button")
        .h(30.0)
        .px(10.0)
        .gap(6.0)
        .items_center()
        .radius(7.0)
        .border(1.0, t.border_strong)
        .hover(t.overlay)
        .cursor(Cursor::Pointer)
        .child(icon(glyph, 13.0).color(t.secondary))
        .child(text(label).font(LINE).color(t.text));
    if busy { b.opacity(0.6) } else { b }
}

/// The dialog: theme files, then Open VSX's community themes.
pub fn view(s: &Teams, d: &AddThemeDialog) -> El {
    let t = Look::current();
    let saved = match s.prefs_keep() {
        Keep::Saved => "Import a VS Code theme or find one on Open VSX. Themes are saved with your preferences.",
        Keep::ThisWindow(_) => "Import a VS Code theme or find one on Open VSX. Themes added here last as long as this window: it doesn't save preferences.",
    };
    let close = col()
        .key("add-theme-close")
        .padding(4.0)
        .radius(6.0)
        .hover(t.overlay)
        .cursor(Cursor::Pointer)
        .child(icon(&icons::X, 14.0).color(t.secondary))
        .on_press(|s: &mut Teams| s.close_layer(Layer::AddThemeDialog));
    let head = row().w_full().px(20.0).pt(18.0).pb(4.0).items_center().justify_between().child(text("Add theme").font(TITLE).color(t.text)).child(close);
    let files = row()
        .key("theme-files")
        .mx(20.0)
        .padding(14.0)
        .gap(12.0)
        .items_center()
        .justify_between()
        .radius(8.0)
        .border(1.0, t.border_strong)
        .border_dash(4.0, 3.0)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text("Theme files").font(STRONG).color(t.text))
                .child(text("VS Code JSON or JSONC, up to 1 MB, one file at a time.").font(SMALL).color(t.tertiary).wrap().w_full()),
        )
        .child(
            button(&t, "import-theme", &icons::UPLOAD, if d.importing { "Importing…" } else { "Import VS Code theme" }, d.importing)
                .on_press_tx(|s: &mut Teams, tx: &mut Tx| s.import_theme_file(tx)),
        );
    let message = d.message.as_ref().map(|m| {
        let (words, color) = match m {
            Ok(w) => (w.as_str(), t.secondary),
            Err(w) => (w.as_str(), t.danger),
        };
        col().key("add-theme-message").mx(20.0).child(text(words).font(LINE).color(color).wrap().w_full())
    });
    let status = |key: &str, words: &str, color: rune::Color| col().key(key).py(6.0).child(text(words).font(LINE).color(color).wrap().w_full());
    let results: Vec<El> = match &s.ui.settings.vsx {
        ThemeSearch::Idle => Vec::new(),
        ThemeSearch::Loading => vec![status("vsx-loading", "Searching Open VSX…", t.tertiary)],
        ThemeSearch::Error(e) => vec![status("vsx-error", e, t.danger)],
        ThemeSearch::Ready(list) if list.is_empty() => vec![status("vsx-none", "No theme extensions match that.", t.tertiary)],
        ThemeSearch::Ready(list) => list.iter().map(|ext| extension_row(&t, d, ext)).collect(),
    };
    let field = text_input(&s.ui.settings.theme_search, LINE)
        .key("vsx-field")
        .single_line()
        .grow(1.0)
        .min_w(0.0)
        .color(t.text)
        .placeholder("Search Open VSX themes", t.tertiary)
        .caret(t.text, t.selection)
        .on_edit(|s: &mut Teams| &mut s.ui.settings.theme_search)
        // Escape goes up the window's chain (closing the dialog), as the
        // other dialogs' fields hand it.
        .on_input_key(|s: &mut Teams, ev, tx: &mut Tx| ev.key == rune::Key::Escape && s.escape(tx))
        .on_submit(|s: &mut Teams, _| s.search_themes());
    let search = row()
        .w_full()
        .gap(8.0)
        .items_center()
        .child(row().grow(1.0).min_w(0.0).h(32.0).px(10.0).radius(7.0).border(1.0, t.border_strong).fill(t.canvas).items_center().child(field))
        .child(button(&t, "vsx-search", &icons::SEARCH, "Search", false).on_press(|s: &mut Teams| s.search_themes()));
    let community = col()
        .mx(20.0)
        .gap(8.0)
        .child(el().w_full().h(1.0).fill(t.border).mb(6.0))
        .child(text("Community themes").font(STRONG).color(t.text))
        .child(text("Find VS Code color themes on open-vsx.org and add every variant an extension ships.").font(SMALL).color(t.tertiary).wrap().w_full())
        .child(search)
        .child(col().key("vsx-results").w_full().max_h(260.0).gap(4.0).scroll(ScrollSpec { stick_bottom: false }).children(results));
    let panel = menu::dialog_glass(&t, col().role("dialog").w_full().max_w(560.0).radius(12.0).gap(12.0))
        .child(head)
        .child(col().px(20.0).child(text(saved).font(LINE).color(t.secondary).wrap().w_full()))
        .child(files)
        .children(message)
        .child(community)
        .child(el().h(6.0));
    menu::modal("add-theme-dialog", panel, false)
}

/// One of Open VSX's extensions, with its Add.
fn extension_row(t: &Look, d: &AddThemeDialog, ext: &Extension) -> El {
    let key = format!("{}/{}", ext.namespace, ext.name);
    let busy = d.installing.as_deref() == Some(key.as_str());
    let title = if ext.display_name.is_empty() { ext.name.clone() } else { ext.display_name.clone() };
    let words = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(1.0)
        .child(text(title).font(STRONG).color(t.text).truncate().w_full())
        .child(text(format!("{key} · {} downloads", ext.downloads)).font(TINY).color(t.tertiary).truncate().w_full())
        .children((!ext.description.is_empty()).then(|| text(ext.description.clone()).font(SMALL).color(t.secondary).truncate().w_full()));
    let pick = ext.clone();
    let add = button(t, &format!("vsx-add-{key}"), &icons::PLUS, if busy { "Adding…" } else { "Add" }, busy).on_press(move |s: &mut Teams| s.install_extension(pick.clone()));
    row().key(format!("vsx-{key}")).w_full().px(10.0).py(8.0).gap(12.0).items_center().radius(8.0).border(1.0, t.border).child(words).child(add)
}
