//! A channel's Files tab: its SharePoint folder, listed through Graph's
//! drive API (the official client embeds a SharePoint page for this; the
//! drive API is the plain way at the same data).

use super::*;
use crate::api::models::DriveEntry;

/// The open channel's folder, and where in it we are.
#[derive(Clone)]
pub(super) struct FilesPanel {
    pub(super) channel_id: String,
    pub(super) drive_id: Option<String>,
    /// The folders opened from the root, each by name and item id.
    pub(super) path: Vec<(String, String)>,
    pub(super) entries: Vec<DriveEntry>,
    pub(super) loading: bool,
    pub(super) error: Option<String>,
}

impl AppRoot {
    pub(super) fn toggle_channel_files(&mut self, group_id: String, channel_id: String, channel_name: String, cx: &mut Context<Self>) {
        if chat!(self).channel_files.is_some() {
            chat!(self).channel_files = None;
            cx.notify();
            return;
        }
        chat!(self).channel_files = Some(FilesPanel { channel_id: channel_id.clone(), drive_id: None, path: vec![(channel_name, String::new())], entries: Vec::new(), loading: true, error: None });
        let client = self.client.clone();
        let conv = channel_id.clone();
        let pane = self.pane;
        self.spawn_api(
            cx,
            async move {
                let (drive, root) = client.channel_files_folder(&group_id, &channel_id).await?;
                let entries = client.drive_children(&drive, &root).await?;
                Ok((drive, root, entries))
            },
            move |this, result, cx| {
                this.enter(pane);
                let Some(panel) = chat!(this).channel_files.as_mut().filter(|p| p.channel_id == conv) else { return };
                panel.loading = false;
                match result {
                    Ok((drive, root, entries)) => {
                        panel.drive_id = Some(drive);
                        if let Some(first) = panel.path.first_mut() {
                            first.1 = root;
                        }
                        panel.entries = entries;
                    }
                    Err(e) => panel.error = Some(format!("Couldn't list the channel's files: {e:#}")),
                }
                cx.notify();
            },
        );
        cx.notify();
    }

    /// Open a folder in the panel, or go back up to one on the path.
    fn open_files_folder(&mut self, depth: usize, folder: Option<(String, String)>, cx: &mut Context<Self>) {
        let Some(panel) = chat!(self).channel_files.as_mut() else { return };
        let Some(drive) = panel.drive_id.clone() else { return };
        panel.path.truncate(depth);
        if let Some(f) = folder {
            panel.path.push(f);
        }
        let Some((_, item)) = panel.path.last().cloned() else { return };
        panel.loading = true;
        panel.error = None;
        let conv = panel.channel_id.clone();
        let client = self.client.clone();
        let pane = self.pane;
        self.spawn_api(cx, async move { client.drive_children(&drive, &item).await }, move |this, result, cx| {
            this.enter(pane);
            let Some(panel) = chat!(this).channel_files.as_mut().filter(|p| p.channel_id == conv) else { return };
            panel.loading = false;
            match result {
                Ok(entries) => panel.entries = entries,
                Err(e) => panel.error = Some(format!("Couldn't open the folder: {e:#}")),
            }
            cx.notify();
        });
        cx.notify();
    }

    pub(super) fn render_files_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::current(cx);
        let Some(panel) = chat!(self).channel_files.as_ref() else { return div().into_any_element() };
        let hover_bg = t.overlay;
        // Breadcrumb: the channel, then each folder opened.
        let mut crumbs = h_flex().px(px(16.)).h(px(40.)).gap(px(4.)).items_center().border_b_1().border_color(t.border);
        for (depth, (name, _)) in panel.path.iter().enumerate() {
            let last = depth + 1 == panel.path.len();
            if depth > 0 {
                crumbs = crumbs.child(icon("chevron-right", 12., t.text_ghost));
            }
            let to = depth + 1;
            crumbs = crumbs.child(
                div()
                    .id(SharedString::from(format!("files-crumb-{depth}")))
                    .px(px(6.))
                    .py(px(3.))
                    .rounded(px(5.))
                    .text_size(px(13.))
                    .text_color(if last { t.text } else { t.text_secondary })
                    .when(last, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .when(!last, |d| d.cursor_pointer().hover(move |d| d.bg(hover_bg)))
                    .child(name.clone())
                    .when(!last, |d| d.on_click(cx.listener(move |this, _, _, cx| this.open_files_folder(to, None, cx)))),
            );
        }
        let depth = panel.path.len();
        let mut list = v_flex().id("files-list").flex_1().min_h_0().overflow_y_scroll().px(px(8.)).py(px(6.));
        if let Some(err) = &panel.error {
            list = list.child(div().px(px(10.)).py(px(12.)).text_size(px(13.)).text_color(t.danger).child(err.clone()));
        } else if panel.loading && panel.entries.is_empty() {
            list = list.child(
                h_flex()
                    .px(px(10.))
                    .py(px(12.))
                    .gap(px(8.))
                    .text_size(px(13.))
                    .text_color(t.text_tertiary)
                    .child(crate::ui::motion::spinner("files-loading", 13., t.text_tertiary))
                    .child("Listing files…"),
            );
        } else if panel.entries.is_empty() {
            list = list.child(div().px(px(10.)).py(px(12.)).text_size(px(13.)).text_color(t.text_tertiary).child("This folder is empty."));
        }
        for entry in &panel.entries {
            let e = entry.clone();
            let size = if e.is_folder {
                match e.child_count {
                    1 => "1 item".to_string(),
                    n => format!("{n} items"),
                }
            } else {
                human_size(e.size)
            };
            let when = if e.modified.is_empty() { String::new() } else { crate::util::short_time(&e.modified) };
            list = list.child(
                h_flex()
                    .id(SharedString::from(format!("file-{}", e.id)))
                    .px(px(10.))
                    .h(px(40.))
                    .gap(px(10.))
                    .items_center()
                    .rounded(px(7.))
                    .cursor_pointer()
                    .hover(move |d| d.bg(hover_bg))
                    .active(|d| d.opacity(0.7))
                    .child(icon(if e.is_folder { "folder" } else { "file" }, 16., if e.is_folder { t.accent } else { t.text_secondary }))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(13.)).text_color(t.text).child(e.name.clone()))
                    .child(div().w(px(90.)).flex_none().text_size(px(11.5)).text_color(t.text_tertiary).child(size))
                    .child(div().w(px(130.)).flex_none().text_size(px(11.5)).text_color(t.text_ghost).child(when))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if e.is_folder {
                            this.open_files_folder(depth, Some((e.name.clone(), e.id.clone())), cx);
                        } else if !e.web_url.is_empty() {
                            cx.open_url(&e.web_url);
                        }
                    })),
            );
        }
        v_flex().size_full().child(crumbs).child(list).into_any_element()
    }
}

fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = bytes as f64;
    let mut u = 0;
    while v >= 1024. && u < UNITS.len() - 1 {
        v /= 1024.;
        u += 1;
    }
    if u == 0 {
        format!("{bytes} B")
    } else {
        format!("{v:.1} {}", UNITS[u])
    }
}
