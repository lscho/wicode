//! Resolve a chat's model choices and encode its thinking preference.
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AgentThinking(pub(crate) ThinkingLevel);

impl AgentThinking {
    pub(crate) fn label(self) -> &'static str {
        crate::layout::thinking_label(self.0)
    }
}

impl App {
    /// 当前供应商可选的模型：优先用供应商的名单，否则退回当前模型一项。
    pub(crate) fn agent_models(&self) -> Vec<String> {
        self.agent_service()
            .map_or_else(Vec::new, |service| service.models())
    }

    pub(in crate::app) fn agent_service(&self) -> Option<winc_config::AiService<'_>> {
        self.config.ai_project_service(self.ai_project_path())
    }

    pub(in crate::app) fn agent_provider_mut(&mut self) -> Option<&mut winc_config::AiProvider> {
        let name = self.agent_service()?.provider?.name.clone();
        self.config.ai_providers.iter_mut().find(|p| p.name == name)
    }

    /// The actual project selection, independent of which provider is open in Settings.
    pub(crate) fn agent_provider_name(&self) -> Option<&str> {
        self.agent_service()?.provider.map(|p| p.name.as_str())
    }

    /// 当前使用的模型。
    pub(crate) fn agent_model(&self) -> Option<&str> {
        self.agent_service()?.model()
    }

    /// 当前使用的思考级别。
    pub(crate) fn agent_thinking(&self) -> AgentThinking {
        AgentThinking(
            self.agent_service()
                .map(|service| service.thinking_level())
                .unwrap_or_default(),
        )
    }

    pub(crate) fn agent_thinking_choices(&self) -> Vec<AgentThinking> {
        self.agent_service().map_or_else(Vec::new, |service| {
            service
                .thinking_profile()
                .levels()
                .map(AgentThinking)
                .collect()
        })
    }

    /// 选择模型：写进当前供应商（没有供应商时写进单项配置）。
    pub(crate) fn set_agent_model(&mut self, model: String) {
        if !self.agent_models().contains(&model) {
            return;
        }
        self.agent.menu = None;
        if let Some(provider) = self.agent_provider_mut() {
            provider.select_model(Some(model));
        }
        self.refresh_agent_provider_usage();
        self.save_config();
        self.request_redraw();
    }

    /// 选择思考级别：写进当前供应商。
    pub(crate) fn set_agent_thinking(&mut self, choice: AgentThinking) {
        if !self.agent_thinking_choices().contains(&choice) {
            return;
        }
        self.agent.menu = None;
        if let Some(provider) = self.agent_provider_mut() {
            provider.select_thinking(choice.0);
        } else {
            self.config.ai_thinking = Some(choice.0);
        }
        self.refresh_agent_provider_usage();
        self.save_config();
        self.request_redraw();
    }
}
