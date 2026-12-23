//! Provider settings pickers and the agent history's text menu.
use super::{App, MenuCommand, MenuEntry, MenuTarget};
use winc_config::AiProtocol;

impl App {
    pub(super) fn run_diff_comment(&mut self) {
        self.overlays.menu_button = None;
        if let Some(menu) = self.overlays.context_menu.take()
            && MenuEntry::offers(&menu.entries, MenuCommand::DiffComment)
            && let Some(anchor) = menu.diff_line
        {
            self.edit_agent_diff_comment(anchor);
        }
    }

    pub(super) fn agent_history_context_menu(&mut self, x: f32, y: f32) -> bool {
        if self.agent_tab_shown()
            && self.agent.menu.is_none()
            && self.hits.agent.list.contains(x, y)
        {
            self.set_focus(crate::app::Focus::AgentHistory);
            self.open_context_menu(MenuTarget::AgentHistory, (x, y));
            return true;
        }
        false
    }

    pub(super) fn agent_history_entries(&self) -> Vec<MenuEntry> {
        let selected = self
            .agent
            .chat
            .layout
            .selection
            .is_some_and(|s| s.anchor != s.head);
        vec![
            MenuEntry::Item(MenuCommand::Copy, selected),
            MenuEntry::Item(MenuCommand::SelectAll, !self.agent.chat.messages.is_empty()),
        ]
    }

    pub(super) fn ai_setting_entries(&self, target: &MenuTarget) -> Vec<MenuEntry> {
        if let MenuTarget::AiRole(role) = *target {
            return (0..=self.settings.listed.ai_models.len())
                .map(|model| MenuEntry::Item(MenuCommand::AiRole(role, model), true))
                .collect();
        }
        if matches!(target, MenuTarget::AiPlanning) {
            return winc_config::Planning::ALL
                .into_iter()
                .map(|choice| MenuEntry::Item(MenuCommand::AiPlanning(choice), true))
                .collect();
        }
        if matches!(target, MenuTarget::AiDelegation) {
            return winc_config::Delegation::ALL
                .into_iter()
                .map(|choice| MenuEntry::Item(MenuCommand::AiDelegation(choice), true))
                .collect();
        }
        if matches!(target, MenuTarget::AiThinking) {
            return self
                .ai_settings_levels()
                .into_iter()
                .map(|level| MenuEntry::Item(MenuCommand::AiThinking(level), true))
                .collect();
        }
        let (count, command): (usize, fn(usize) -> MenuCommand) = match target {
            MenuTarget::AiProjectProvider => (
                self.config.ai_providers.len() + 1,
                MenuCommand::AiProjectProvider,
            ),
            MenuTarget::AiModelPick => (
                self.ai_settings_service().models().len(),
                MenuCommand::AiModelPick,
            ),
            MenuTarget::AiProtocol => (AiProtocol::ALL.len(), MenuCommand::AiProtocol),
            _ => return Vec::new(),
        };
        (0..count)
            .map(|i| MenuEntry::Item(command(i), true))
            .collect()
    }

    pub(super) fn run_ai_setting(&mut self, command: MenuCommand) {
        match command {
            MenuCommand::AiProjectProvider(index) => self.select_project_ai_provider(index),
            MenuCommand::AiRole(role, i) => {
                if i == 0 {
                    self.select_ai_role_model(role, None);
                } else if let Some(id) = self.settings.listed.ai_models.get(i - 1).cloned() {
                    self.select_ai_role_model(role, Some(&id));
                }
            }
            MenuCommand::AiModelPick(index) => self.select_ai_settings_model(index),
            MenuCommand::AiProtocol(index) => {
                if let Some(&protocol) = AiProtocol::ALL.get(index) {
                    self.set_ai_protocol(protocol);
                }
            }
            MenuCommand::AiPlanning(choice) => {
                self.config.ai_agent.planning = Some(choice);
                self.save_config();
                self.request_redraw();
            }
            MenuCommand::AiDelegation(choice) => {
                self.config.ai_agent.delegation = Some(choice);
                self.save_config();
                self.request_redraw();
            }
            MenuCommand::AiThinking(level) => self.set_ai_settings_thinking(level),
            _ => {}
        }
    }
}
