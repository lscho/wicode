//! Resolve one context window for the chat indicator and the request budget.
use super::{AiService, model_spec_id};

/// Origin of the effective token limit. An unknown limit leaves budgeting to the caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextWindowSource {
    /// Explicit override for this service and model ID.
    Manual,
    /// Advertised by this service's model catalog.
    Provider,
    /// A known model specification. A gateway may impose a smaller window.
    Model,
}

impl AiService<'_> {
    /// Context size and its origin, scoped to the resolved service and full wire ID.
    pub fn context_window_info(self) -> Option<(usize, ContextWindowSource)> {
        let model = self.model()?;
        let overrides = self
            .provider
            .map_or(&self.config.ai_context_windows, |p| &p.context_windows);
        if let Some(&n) = overrides.get(model).filter(|&&n| n > 0) {
            return Some((n as usize, ContextWindowSource::Manual));
        }
        if let Some(&n) = self
            .provider
            .and_then(|p| p.reported_windows.get(model))
            .filter(|&&n| n > 0)
        {
            return Some((n as usize, ContextWindowSource::Provider));
        }
        known_window(model).map(|n| (n, ContextWindowSource::Model))
    }

    /// Effective window for the request including input, tools and output.
    pub fn context_window(self) -> Option<usize> {
        self.context_window_info().map(|(tokens, _)| tokens)
    }
}

// Match explicit variants only. In particular, chat, audio and hosted variants
// with unknown limits should not inherit a larger model's budget by prefix.
fn known_window(model: &str) -> Option<usize> {
    Some(match model_spec_id(model).as_ref() {
        "deepseek-flash"
        | "deepseek-v4-flash"
        | "deepseek-v4-flash-vision-exp"
        | "deepseek-v4.1-flash"
        | "deepseek-v4.1-flash-1017"
        | "deepseek-v4.1-flash-1214"
        | "deepseek-v4-pro"
        | "deepseek-v4-pro-0813"
        | "glm-5.3-flash"
        | "glm-5.3-flashx"
        | "claude-opus-4-6"
        | "claude-sonnet-4-6"
        | "claude-opus-4-7"
        | "claude-opus-4-8"
        | "claude-opus-5"
        | "claude-sonnet-5"
        | "claude-fable-5"
        | "claude-fable-5-1"
        | "claude-fable-5-2"
        | "claude-mythos-5"
        | "claude-mythos-5-1"
        | "claude-mythos-5-2"
        | "claude-opus-5-5"
        | "claude-sonnet-5-5"
        | "claude-haiku-5-5" => 1_000_000,
        "gemini-2.5-flash" => 1_048_576,
        "claude-opus-4-0" | "claude-opus-4-1" | "claude-opus-4-5" | "claude-sonnet-4-0"
        | "claude-sonnet-4-5" | "claude-haiku-4-5" => 200_000,
        "gpt-5.4" | "gpt-5.4-pro" => 1_050_000,
        "gpt-5.4-mini" | "gpt-5" => 400_000,
        "gpt-4.1" => 1_047_576,
        "gpt-4o" => 128_000,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::{ContextWindowSource::*, known_window};
    use crate::Config;
    use std::path::Path;

    #[test]
    fn context_window_lookup_is_scoped_to_project_provider_and_full_model_id() {
        let (mut cfg, problems) = Config::parse(
            r#"{"ai":{"model":"workbuddy/deepseek-v4.1-flash",
            "contextWindows":{"workbuddy/deepseek-v4.1-flash":2048},
            "projectProviders":{"/project":"B"},"providers":[
                {"name":"A","model":"workbuddy/deepseek-v4.1-flash","models":["custom"],
                 "reportedContextWindows":{"deepseek-v4.1-flash":4096}},
                {"name":"B","model":"workbuddy/deepseek-v4.1-flash",
                 "reportedContextWindows":{"workbuddy/deepseek-v4.1-flash":65536},
                 "contextWindows":{"workbuddy/deepseek-v4.1-flash":32768}}
            ]}}"#,
        );
        assert!(problems.is_empty(), "{problems:?}");
        let current = cfg.ai_default_service();
        assert_eq!(current.context_window_info(), Some((1_000_000, Model)));
        assert_eq!(
            current.for_model("custom").unwrap().context_window_info(),
            None
        );
        let project = Some(Path::new("/project"));
        assert_eq!(
            cfg.ai_project_service(project)
                .unwrap()
                .context_window_info(),
            Some((32768, Manual))
        );
        cfg.ai_providers[1].context_windows.clear();
        assert_eq!(
            cfg.ai_project_service(project)
                .unwrap()
                .context_window_info(),
            Some((65536, Provider))
        );
        cfg.ai_providers.clear();
        assert!(cfg.ai_project_service(project).is_none());
        assert_eq!(
            cfg.ai_default_service().context_window_info(),
            Some((2048, Manual))
        );
        cfg.set_ai_context_window(None);
        assert_eq!(cfg.ai_service_context_window(), Some(1_000_000));
    }

    #[test]
    fn context_window_specs_handle_namespaces_and_snapshots_but_not_unknown_variants() {
        assert_eq!(
            known_window("workbuddy/DeepSeek-V4.1-Flash-1214"),
            Some(1_000_000)
        );
        assert_eq!(known_window("workbuddy/glm-5.3-flash"), Some(1_000_000));
        assert_eq!(known_window("models/gemini-2.5-flash"), Some(1_048_576));
        assert_eq!(
            known_window("anthropic/claude-sonnet-4-6-20260217"),
            Some(1_000_000)
        );
        assert_eq!(known_window("openai/gpt-4.1-2025-04-14"), Some(1_047_576));
        for id in [
            "custom/deepseek-v4.1-flash-8k",
            "gpt-4o-audio-preview",
            "中文模型",
            "",
        ] {
            assert_eq!(known_window(id), None);
        }
    }
}
