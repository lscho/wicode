//! Resolve a chat's model choices and encode its thinking preference.
use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AgentThinking {
    Provider(ThinkingLevel),
    Codex(Option<String>),
}

impl AgentThinking {
    pub(crate) fn label(&self) -> &str {
        use crate::layout::thinking_label;
        match self {
            Self::Provider(level) => thinking_label(*level),
            Self::Codex(None) => thinking_label(ThinkingLevel::Default),
            Self::Codex(Some(effort)) => match ThinkingLevel::from_key(effort) {
                Some(level) => thinking_label(level),
                None => effort,
            },
        }
    }
}

impl AgentChat {
    pub(super) fn codex_model(&self) -> Option<&codex::Model> {
        let session = self.codex.as_ref()?;
        self.codex_models.iter().find(|model| {
            session
                .model
                .as_ref()
                .map_or(model.default_model, |id| &model.id == id)
        })
    }
}

impl App {
    /// 当前供应商可选的模型：优先用供应商的名单，否则退回当前模型一项。
    pub(crate) fn agent_models(&self) -> Vec<String> {
        if self.agent.chat.codex.is_some() {
            return self
                .agent
                .chat
                .codex_models
                .iter()
                .map(|model| model.id.clone())
                .collect();
        }
        self.agent_service()
            .map_or_else(Vec::new, |service| service.models())
    }

    pub(in crate::app) fn agent_service(&self) -> Option<winc_config::AiService<'_>> {
        self.config.ai_project_service(self.session_path())
    }

    pub(in crate::app) fn agent_provider_mut(&mut self) -> Option<&mut winc_config::AiProvider> {
        let name = self.agent_service()?.provider?.name.clone();
        self.config.ai_providers.iter_mut().find(|p| p.name == name)
    }

    /// 当前使用的模型。
    pub(crate) fn agent_model(&self) -> Option<&str> {
        if let Some(c) = &self.agent.chat.codex {
            return c
                .model
                .as_deref()
                .or_else(|| self.agent.chat.codex_model().map(|model| model.id.as_str()))
                .or(Some("Codex"));
        }
        self.agent_service()?.model()
    }

    /// 当前使用的思考级别。
    pub(crate) fn agent_thinking(&self) -> AgentThinking {
        if let Some(c) = &self.agent.chat.codex {
            return AgentThinking::Codex(c.effort.clone());
        }
        AgentThinking::Provider(
            self.agent_service()
                .map(|service| service.thinking_level())
                .unwrap_or_default(),
        )
    }

    pub(crate) fn agent_thinking_choices(&self) -> Vec<AgentThinking> {
        if self.agent.chat.codex.is_some() {
            let efforts = self
                .agent
                .chat
                .codex_model()
                .into_iter()
                .flat_map(|model| &model.efforts);
            return std::iter::once(AgentThinking::Codex(None))
                .chain(efforts.map(|effort| AgentThinking::Codex(Some(effort.clone()))))
                .collect();
        }
        self.agent_service().map_or_else(Vec::new, |service| {
            service
                .thinking_profile()
                .levels()
                .map(AgentThinking::Provider)
                .collect()
        })
    }

    pub(crate) fn agent_default_thinking(&self) -> Option<AgentThinking> {
        self.agent
            .chat
            .codex_model()
            .and_then(|model| model.default_effort.clone())
            .map(|effort| AgentThinking::Codex(Some(effort)))
    }

    /// 选择模型：写进当前供应商（没有供应商时写进单项配置）。
    pub(crate) fn set_agent_model(&mut self, model: String) {
        if !self.agent_models().contains(&model) {
            return;
        }
        if let Some(c) = &mut self.agent.chat.codex {
            if c.model.as_ref() != Some(&model) {
                c.model = Some(model);
                c.effort = None;
                self.agent.chat.usage = None;
                self.estimate_agent_history();
            }
            self.agent.menu = None;
            self.save_agent_chat();
            self.request_redraw();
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
        match choice {
            AgentThinking::Codex(effort) => {
                if let Some(session) = &mut self.agent.chat.codex {
                    session.effort = effort;
                    self.save_agent_chat();
                }
            }
            AgentThinking::Provider(level) => {
                if let Some(provider) = self.agent_provider_mut() {
                    provider.select_thinking(level);
                } else {
                    self.config.ai_thinking = Some(level);
                }
                self.refresh_agent_provider_usage();
                self.save_config();
            }
        }
        self.request_redraw();
    }
}
