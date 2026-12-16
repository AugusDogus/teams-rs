//! Chat history fetched around a specific message. Keep the newest page,
//! pending sends and delta cursor intact when jumping across a long gap.

use teams_core::api::models::MessagesPage;
use teams_model::{MessageVm, vm::build_message_list};

use super::{Older, Pane, Teams, message_id_key, normalize_conv_history};

/// The two loaded messages on either side of a missing stretch of history.
#[derive(Clone, Copy)]
struct Gap {
    after: i64,
    before: i64,
    loading: bool,
}

#[derive(Default)]
pub(crate) struct Gaps {
    missing: Vec<Gap>,
}

impl Gaps {
    pub(crate) fn is_empty(&self) -> bool {
        self.missing.is_empty()
    }

    pub(crate) fn recent<'a>(&self, rows: &'a [MessageVm]) -> &'a [MessageVm] {
        let Some(start) = self.missing.iter().map(|gap| gap.before).max() else { return rows };
        &rows[rows.partition_point(|m| message_id_key(&m.id) < start)..]
    }

    pub(crate) fn after(&self, id: &str) -> Option<(i64, bool)> {
        if self.is_empty() {
            return None;
        }
        let id = id.parse().ok()?;
        self.missing.iter().find(|gap| gap.after == id).map(|gap| (id, gap.loading))
    }

    // A second jump can split an existing gap, shrink it or close it.
    pub(super) fn cover(&mut self, rows: &[MessageVm]) {
        if self.is_empty() {
            return;
        }
        if let Some((lo, hi)) = bounds(rows) {
            self.cover_range(lo, hi);
        }
    }

    fn cover_range(&mut self, lo: i64, hi: i64) {
        let mut split = None;
        self.missing.retain_mut(|gap| {
            if lo >= gap.before || hi <= gap.after {
                return true;
            }
            if lo > gap.after {
                if hi < gap.before {
                    split = Some(Gap { after: hi, before: gap.before, loading: false });
                }
                gap.before = lo;
                return true;
            }
            gap.after = hi;
            gap.loading = false;
            hi < gap.before
        });
        self.missing.extend(split);
    }
}

fn bounds(rows: &[MessageVm]) -> Option<(i64, i64)> {
    let mut ids = rows.iter().filter_map(|m| m.id.parse::<i64>().ok());
    let first = ids.next()?;
    Some(ids.fold((first, first), |(lo, hi), id| (lo.min(id), hi.max(id))))
}

impl Teams {
    pub(crate) fn merge_context(&mut self, pane: Pane, target: i64, page: MessagesPage) {
        let fresh = build_message_list(&self.m.read().me.id, page.messages);
        let target = target.to_string();
        if !fresh.iter().any(|m| m.id == target) {
            return;
        }
        let Some((first, last)) = bounds(&fresh) else { return };
        let mut model = self.m.write();
        let Some(conv) = model.conv_mut(pane) else { return };
        normalize_conv_history(conv);
        let oldest = conv.messages().iter().filter(|m| !m.pending).find_map(|m| m.id.parse::<i64>().ok());
        conv.net.gaps.cover_range(first, last);
        if oldest.is_none_or(|id| first < id) {
            if let Some(before) = oldest && last < before {
                conv.net.gaps.missing.push(Gap { after: last, before, loading: false });
            }
            conv.net.older = page.backward_link.map_or(Older::None, Older::Next);
        }
        drop(model);
        self.merge_history(pane, fresh);
    }

    pub(crate) fn fill_history_gap(&mut self, pane: Pane, after: i64) {
        let (id, visit) = {
            let model = self.m.read();
            let Some(conv) = &model.panes[pane.ix()].conv else { return };
            if !conv.net.gaps.missing.iter().any(|gap| gap.after == after && !gap.loading) {
                return;
            }
            (conv.id.clone(), conv.net.opened_at)
        };
        let sent = self.svc.spawn(
            move |client| async move { client.get_messages_around(&id, after).await },
            move |s, result, _| {
                if !s.same_visit(pane, visit) {
                    return false;
                }
                if let Ok(page) = result {
                    s.merge_context(pane, after, page);
                }
                if s.set_gap_loading(pane, after, false) {
                    s.notify("Couldn’t load more messages. Try again.");
                }
                true
            },
        );
        if sent {
            self.set_gap_loading(pane, after, true);
        }
    }

    // A successful page moves or removes the boundary. If it is still
    // here after the request, leave the reader a working retry button.
    fn set_gap_loading(&mut self, pane: Pane, after: i64, loading: bool) -> bool {
        let mut model = self.m.write();
        let Some(conv) = model.conv_mut(pane) else { return false };
        let Some(gap) = conv.net.gaps.missing.iter_mut().find(|gap| gap.after == after) else { return false };
        gap.loading = loading;
        true
    }
}

#[cfg(test)]
#[path = "context_tests.rs"]
mod tests;
