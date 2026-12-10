//! Skill completion for the first slash command in the compose field.
use super::*;
use crate::app::Focus;
use winit::keyboard::{Key, NamedKey};

fn skill_command_text(draft: &str) -> &str {
    let draft = draft.trim_start();
    draft
        .strip_prefix("/plan ")
        .or_else(|| draft.strip_prefix("/web "))
        .map_or(draft, str::trim_start)
}

fn query(draft: &str) -> Option<&str> {
    let token = skill_command_text(draft).strip_prefix('/')?;
    let token = token.strip_prefix("skill:").unwrap_or(token);
    (!token.contains(char::is_whitespace)).then_some(token)
}

fn invocation(name: &str) -> String {
    let command = format!("/{name}");
    if commands::is_local_command(&command)
        || matches!(
            command.as_str(),
            "/goal" | "/review" | "/mcp" | "/account" | "/plan" | "/web"
        )
        || name.starts_with("skill:")
    {
        format!("/skill:{name}")
    } else {
        command
    }
}

impl App {
    pub(in crate::app) fn agent_input_changed(&mut self) {
        let open = self
            .agent
            .menu
            .is_some_and(|menu| menu.kind == AgentMenuKind::Skill);
        if self.agent.chat.approval.is_none()
            && !self.agent.chat.running()
            && let Some(prefix) = query(self.agent.chat.input.text())
        {
            if !open && (prefix.is_empty() || self.agent.chat.skills.is_empty()) {
                self.refresh_agent_skills();
            }
            if !self.skill_matches().is_empty() {
                self.agent.menu = Some(AgentMenu {
                    kind: AgentMenuKind::Skill,
                });
                self.agent.skill_cursor = 0;
                self.agent.menu_scroll = 0;
                return;
            }
        }
        if open {
            self.agent.menu = None;
        }
    }

    fn skill_matches(&self) -> Vec<&Skill> {
        let Some(query) = query(self.agent.chat.input.text()) else {
            return Vec::new();
        };
        let prefix = query.to_lowercase();
        self.agent
            .chat
            .skills
            .iter()
            .filter(|skill| {
                !skill.name.contains(char::is_whitespace)
                    && skill.name.to_lowercase().starts_with(&prefix)
            })
            .collect()
    }

    pub(crate) fn agent_skill_choices(&self) -> Vec<(String, String)> {
        self.skill_matches()
            .into_iter()
            .map(|skill| (invocation(&skill.name), skill.description.clone()))
            .collect()
    }

    pub(in crate::app) fn on_key_agent_skill(&mut self, key: &Key) -> bool {
        if !self
            .agent
            .menu
            .is_some_and(|menu| menu.kind == AgentMenuKind::Skill)
        {
            return false;
        }
        match key {
            Key::Named(NamedKey::ArrowUp | NamedKey::ArrowDown) => {
                self.move_agent_skill(*key == Key::Named(NamedKey::ArrowDown));
            }
            Key::Named(NamedKey::Enter | NamedKey::Tab) => {
                self.choose_agent_skill(self.agent.skill_cursor);
            }
            Key::Named(NamedKey::Escape) if self.agent.chat.approval.is_none() => {
                self.agent.menu = None;
                self.request_redraw();
            }
            _ => return false,
        }
        true
    }

    fn move_agent_skill(&mut self, down: bool) {
        let count = self.skill_matches().len();
        if count == 0 {
            return;
        }
        self.agent.skill_cursor = if down {
            (self.agent.skill_cursor + 1) % count
        } else {
            self.agent.skill_cursor.checked_sub(1).unwrap_or(count - 1)
        };
        let visible = self.hits.agent.menu.len().max(1);
        let at = self.agent.skill_cursor;
        self.agent.menu_scroll = self
            .agent
            .menu_scroll
            .clamp((at + 1).saturating_sub(visible), at);
        self.request_redraw();
    }

    pub(in crate::app) fn choose_agent_skill(&mut self, index: usize) {
        let Some(skill) = self.skill_matches().get(index).copied() else {
            return;
        };
        let draft = self.agent.chat.input.text();
        let prefix = draft.len() - skill_command_text(draft).len();
        let completed = format!(
            "{}{command} ",
            &draft[..prefix],
            command = invocation(&skill.name)
        );
        self.agent.menu = None;
        self.set_focus(Focus::AgentInput);
        self.agent.chat.input.set_text(&completed);
        self.agent.chat.input.set_caret(completed.len(), false);
        self.reset_blink();
        self.request_redraw();
    }

    pub(super) fn agent_skill_awaits_task(&self) -> bool {
        let command = skill_command_text(self.agent.chat.input.text());
        command.trim_end() != command
            && self
                .agent
                .chat
                .skills
                .iter()
                .any(|skill| invocation(&skill.name) == command.trim_end())
    }
}
