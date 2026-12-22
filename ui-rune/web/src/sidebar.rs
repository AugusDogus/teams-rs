//! Local edits to the same roster and sections the window is browsing.
use crate::{Pane, Teams};
use teams_model::{ChatDrop, ChatVm};

impl Teams {
    pub(crate) fn update_sample_group(&mut self, conv: &str, update: impl FnOnce(&mut ChatVm)) {
        let mut model = self.m.write();
        let sidebar = &mut model.sidebar;
        let Some(chat) = sidebar.folders.iter_mut().flat_map(|f| &mut f.chats).chain(&mut sidebar.recent).find(|c| c.id == conv) else { return };
        update(chat);
        chat.members_label = teams_model::vm::members_label(&chat.member_ids, &sidebar.names).unwrap_or_default();
        if !chat.titled {
            chat.title = if chat.members_label.is_empty() { "Group chat".into() } else { chat.members_label.clone() };
        }
        let title = chat.title.clone();
        for p in &mut model.panes {
            if let Some(open) = p.conv.as_mut().filter(|c| c.id == conv) {
                open.title.clone_from(&title);
                p.rev += 1;
            }
        }
        drop(model);
        self.refresh_sidebar();
    }

    pub(crate) fn hide_sample_chat(&mut self, id: &str) {
        let next = {
            let sidebar = &mut self.m.write().sidebar;
            let mut lists = sidebar.folders.iter_mut().map(|f| &mut f.chats).chain(std::iter::once(&mut sidebar.recent));
            if let Some(chat) = lists.find_map(|chats| chats.iter().position(|c| c.id == id).map(|i| chats.remove(i))) {
                self.ui.web.hidden.push(chat);
            }
            sidebar.recent.first().or_else(|| sidebar.folders.iter().flat_map(|f| &f.chats).next()).map(|chat| chat.id.clone())
        };
        if self.open_id(Pane::Main).as_deref() == Some(id) && let Some(next) = next {
            self.open(Pane::Main, &next, None);
        }
        self.refresh_sidebar();
    }

    pub(crate) fn reveal_sample_chat(&mut self, id: &str) {
        if let Some(i) = self.ui.web.hidden.iter().position(|c| c.id == id) {
            self.m.write().sidebar.recent.insert(0, self.ui.web.hidden.remove(i));
            self.refresh_sidebar();
        }
    }

    pub(crate) fn drop_sample_chat(&mut self, id: &str, drop: ChatDrop) {
        let (target, index) = match drop {
            ChatDrop::SectionTop(section) => (Some(section), 0),
            ChatDrop::OutOfSections => (None, 0),
            ChatDrop::OnChat { section, chat, after } => {
                if chat == id { return }
                let Some(index) = self.m.read().sidebar.folders.iter().find(|f| f.id == section)
                    .and_then(|f| f.chats.iter().position(|c| c.id == chat)) else { return };
                let adjust = after && self.section_of(id).as_ref() != Some(&section);
                (Some(section), index + usize::from(adjust))
            }
        };
        if let Some(target) = &target && !self.m.read().sidebar.folders.iter().any(|f| &f.id == target) {
            return;
        }
        self.move_chat_row(id, target.as_deref(), index);
    }
}
