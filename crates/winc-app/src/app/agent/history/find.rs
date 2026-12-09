//! In-chat search controls and reveal behavior.
use super::super::*;

impl AgentChat {
    fn show_history_match(&mut self, asynchronous: bool) -> bool {
        let Some(hit) = self.layout.search.as_ref().and_then(|s| s.active) else {
            return false;
        };
        self.reveal_step_group(hit.row);
        if let Role::Tool(tool) = &mut self.messages[hit.row].role {
            tool.expanded = true;
        }
        let original = &self.messages[hit.row];
        let cached = original
            .text
            .object()
            .and_then(|object| self.layout.bodies.result(object));
        let search = self.layout.search.as_mut().unwrap();
        if asynchronous && original.text.object().is_some() && cached.is_none() {
            if search.awaiting_body != Some(hit) {
                search.awaiting_body = Some(hit);
                self.layout.reveal(hit.row);
            }
            return true;
        }
        search.awaiting_body = None;
        if let history::MatchPart::Block(b) = hit.part {
            let resolved = match cached {
                Some(Some(text)) => Some(text.to_owned()),
                Some(None) => None,
                None if original.text.object().is_some() => self
                    .read_body(original)
                    .ok()
                    .map(std::borrow::Cow::into_owned),
                None => None,
            }
            .map(|text| Message {
                role: original.role.clone(),
                text: text.into(),
            });
            let message = resolved.as_ref().unwrap_or(original);
            if message.text.as_bytes().contains(&b'<') || self.folded_code.contains_key(&hit.row) {
                let search = self.layout.search.as_ref().unwrap();
                let mut next = history::details::Numbers::default();
                let mut blocks =
                    history::row_blocks(message, self.streaming == Some(hit.row), true);
                for (i, block) in blocks.iter_mut().take(b + 1).enumerate() {
                    let focus = (i == b).then_some((search.pattern.as_ref(), hit.nth));
                    let view = history::details::prepare(
                        block,
                        i,
                        &mut next,
                        self.toggled_details.get(&hit.row),
                        focus,
                        |_, _, _| false,
                    );
                    if let Some(id) = view.matched_code
                        && let Some(folds) = self.folded_code.get_mut(&hit.row)
                    {
                        folds.remove(&id);
                        if folds.is_empty() {
                            self.folded_code.remove(&hit.row);
                        }
                    }
                    for (id, toggle) in view.reveal {
                        let ids = self.toggled_details.entry(hit.row).or_default();
                        if toggle {
                            ids.insert(id);
                        } else {
                            ids.remove(&id);
                        }
                    }
                }
            }
        }
        self.layout.reveal(hit.row);
        true
    }
}

impl App {
    pub(crate) fn refresh_agent_history_search(&mut self) {
        let chat = &mut self.agent.chat;
        if chat.layout.search.is_none() {
            return;
        }
        let store = chat.object_store();
        let search = chat.layout.search.as_mut().unwrap();
        let previous = search.active;
        let loaded = search.refresh(
            &chat.messages,
            chat.streaming,
            store.as_ref(),
            self.link.proxy.as_ref(),
        );
        let body_arrived = search
            .awaiting_body
            .and_then(|hit| chat.messages.get(hit.row)?.text.object())
            .is_some_and(|object| chat.layout.bodies.result(object).is_some());
        if previous != search.active || loaded || body_arrived {
            chat.show_history_match(self.link.proxy.is_some());
        }
    }

    pub(in crate::app) fn prompt_agent_search(&mut self) {
        let mut field = TextField::default();
        if let Some(search) = &self.agent.chat.layout.search {
            field.set_text(&search.query);
            field.select_all();
        }
        self.open_prompt(crate::app::PromptKind::AgentHistory, field);
    }

    pub(in crate::app) fn find_agent_message(&mut self, query: &str) {
        let query = query.trim();
        self.agent.chat.layout.search = (!query.is_empty())
            .then(|| history::HistorySearch::new(query))
            .flatten();
        self.refresh_agent_history_search();
        if !query.is_empty()
            && self
                .agent
                .chat
                .layout
                .search
                .as_ref()
                .is_none_or(|s| s.total() == 0 && !s.loading())
        {
            self.agent.chat.layout.search = None;
            self.notify(
                crate::app::NoticeKind::Info,
                t!("workspace-search-no-results").to_owned(),
            );
        }
        self.request_redraw();
    }

    pub(in crate::app) fn step_agent_match(&mut self, backwards: bool) {
        self.refresh_agent_history_search();
        let chat = &mut self.agent.chat;
        if let Some(search) = &mut chat.layout.search {
            search.step(backwards);
            chat.show_history_match(self.link.proxy.is_some());
            self.refresh_agent_history_search();
            self.request_redraw();
        }
    }
}
