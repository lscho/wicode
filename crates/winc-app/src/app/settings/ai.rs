//! Edit provider credentials and catalogs independently of the current project's binding.

use super::*;
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicU64, Ordering};
use winc_config::{AiProvider, AiService, ModelThinking, ThinkingLevel};
use winc_editor::ai::{ModelInfo, fetch_endpoint_catalog, service_endpoint_for};

#[derive(Debug, PartialEq, Eq)]
pub(super) struct ServiceTarget {
    provider: Option<String>,
    url: String,
    protocol: winc_config::AiProtocol,
    credentials: [u8; 32],
    reference: Option<String>,
}

impl ServiceTarget {
    fn new(service: AiService<'_>) -> Self {
        let endpoint = service_endpoint_for(service);
        let mut credentials = Sha256::new();
        credentials.update(endpoint.api_key.unwrap_or_default().as_bytes());
        for (key, value) in &endpoint.headers {
            credentials.update([0]);
            credentials.update(key.as_bytes());
            credentials.update([0]);
            credentials.update(value.as_bytes());
        }
        Self {
            provider: service.provider.map(|p| p.name.clone()),
            url: endpoint.base_url,
            protocol: service.protocol(),
            credentials: credentials.finalize().into(),
            reference: service.key_reference().map(str::to_owned),
        }
    }

    fn still_matches(&self, cfg: &Config) -> bool {
        let service = match &self.provider {
            Some(name) => cfg.ai_named_service(name),
            None if cfg.ai_providers.is_empty() => Some(cfg.ai_default_service()),
            None => None,
        };
        service.is_some_and(|service| self == &Self::new(service))
    }
}

#[derive(Debug)]
pub(super) struct KeyWrite {
    target: ServiceTarget,
    superseded: bool,
    saved: std::sync::mpsc::Receiver<Result<String, String>>,
}

impl App {
    pub(crate) fn ai_settings_service(&self) -> AiService<'_> {
        self.settings
            .ai_provider
            .as_deref()
            .and_then(|name| self.config.ai_named_service(name))
            .unwrap_or_else(|| self.config.ai_default_service())
    }

    pub(super) fn ai_settings_provider_mut(&mut self) -> Option<&mut AiProvider> {
        let name = self.ai_settings_service().provider?.name.clone();
        self.config.ai_providers.iter_mut().find(|p| p.name == name)
    }

    pub(in crate::app) fn ai_settings_levels(&self) -> Vec<ThinkingLevel> {
        self.ai_settings_service()
            .thinking_profile()
            .levels()
            .collect()
    }

    pub(crate) fn ai_settings_loading(&self) -> bool {
        let name = self.ai_settings_service().provider.map(|p| p.name.as_str());
        self.settings
            .model_reads
            .values()
            .any(|target| target.provider.as_deref() == name)
    }

    pub(super) fn save_ai_setting_key(&mut self, value: Option<String>) {
        let target = ServiceTarget::new(self.ai_settings_service());
        self.settings_cancel_field();
        if target.reference.is_some() && value.as_deref() == Some(crate::credentials::SAVED_AI_KEY)
        {
            return;
        }
        for pending in self
            .settings
            .key_writes
            .values_mut()
            .filter(|p| p.target.provider == target.provider)
        {
            pending.superseded = true;
        }
        self.settings
            .model_reads
            .retain(|_, read| read.provider != target.provider);
        let Some(secret) = value else {
            self.install_ai_key(target, None);
            return;
        };
        static NEXT_WRITE: AtomicU64 = AtomicU64::new(1);
        let ticket = NEXT_WRITE.fetch_add(1, Ordering::Relaxed);
        let url = target.url.clone();
        let (sender, saved) = std::sync::mpsc::channel();
        self.settings.key_writes.insert(
            ticket,
            KeyWrite {
                target,
                superseded: false,
                saved,
            },
        );
        self.spawn_blocking_then(UserEvent::AiKeySaved(ticket), move || {
            let result = crate::credentials::save_ai_key(&url, &secret);
            if let Err(std::sync::mpsc::SendError(Ok(unused))) = sender.send(result) {
                crate::credentials::forget_ai_key(unused);
            }
        });
    }

    pub(in crate::app) fn ai_key_saved(&mut self, ticket: u64) {
        let Some(job) = self.settings.key_writes.remove(&ticket) else {
            return;
        };
        let result = job
            .saved
            .recv()
            .unwrap_or_else(|_| Err(t!("settings-ai-vault-error").to_owned()));
        if job.superseded || !job.target.still_matches(&self.config) {
            if let Ok(unused) = result {
                crate::credentials::forget_ai_key(unused);
            }
            return;
        }
        match result {
            Ok(reference) => self.install_ai_key(job.target, Some(reference)),
            Err(error) => self.notify(NoticeKind::Error, error),
        }
        self.request_redraw();
    }

    fn install_ai_key(&mut self, target: ServiceTarget, reference: Option<String>) {
        if let Some(name) = &target.provider {
            let Some(provider) = self
                .config
                .ai_providers
                .iter_mut()
                .find(|p| p.name == *name)
            else {
                return;
            };
            provider.api_key = None;
            provider.key_reference = reference;
        } else {
            self.config.ai_api_key = None;
            self.config.ai_key_reference = reference;
        }
        self.save_config();
        self.forget_unused_ai_key(target.reference);
    }

    fn forget_unused_ai_key(&self, reference: Option<String>) {
        let Some(id) = reference else { return };
        let uses = |config: &Config| {
            config.ai_key_reference.as_ref() == Some(&id)
                || config
                    .ai_providers
                    .iter()
                    .any(|p| p.key_reference.as_ref() == Some(&id))
        };
        if !uses(&self.config) && !uses(&self.store.saved_config) {
            crate::credentials::forget_ai_key(id);
        }
    }

    /// Change the service displayed in Settings.
    pub(in crate::app) fn select_ai_provider(&mut self, index: usize) {
        let Some(provider) = self.config.ai_providers.get(index) else {
            return;
        };
        self.settings.ai_provider = Some(provider.name.clone());
        self.refresh_ai_settings_rows();
        self.request_redraw();
    }

    /// Bind this workspace, or change the default from a window without a workspace.
    pub(in crate::app) fn select_project_ai_provider(&mut self, index: usize) {
        let provider = if index == 0 {
            None
        } else {
            let Some(provider) = self.config.ai_providers.get(index - 1) else {
                return;
            };
            Some(provider.name.clone())
        };
        if let Some(path) = self.session_path() {
            let Some(path) = path.to_str().map(str::to_owned) else {
                self.notify(NoticeKind::Warning, t!("settings-ai-project-path-invalid"));
                return;
            };
            if let Some(provider) = provider {
                self.config.ai_project_providers.insert(path, provider);
            } else {
                self.config.ai_project_providers.remove(&path);
            }
        } else {
            self.config.ai_provider = provider;
        }
        self.refresh_agent_provider_usage();
        self.save_config();
        self.request_redraw();
    }

    pub(super) fn add_ai_provider(&mut self, name: String) -> Result<(), &'static str> {
        if self.config.ai_providers.iter().any(|p| p.name == name) {
            return Err(t!("settings-ai-provider-name-used"));
        }
        if self.config.ai_providers.is_empty() && self.has_legacy_ai_service() {
            self.migrate_ai_provider(&name);
        }
        let protocol = winc_config::AiProtocol::default();
        self.config.ai_providers.push(AiProvider::new(
            name.clone(),
            protocol,
            protocol.default_base_url().to_owned(),
        ));
        self.settings.ai_provider = Some(name);
        self.refresh_ai_settings_rows();
        self.save_config();
        self.request_redraw();
        Ok(())
    }

    pub(super) fn has_legacy_ai_service(&self) -> bool {
        self.config.ai_model.is_some()
            || self.config.ai_base_url.is_some()
            || self.config.ai_api_key.is_some()
            || self.config.ai_key_reference.is_some()
            || !self.config.ai_headers.is_empty()
    }

    fn migrate_ai_provider(&mut self, new_name: &str) {
        let mut name = t!("settings-ai-provider-legacy").to_owned();
        if name == new_name {
            name.push_str(" (1)");
        }
        let protocol = self.config.ai_protocol.take().unwrap_or_default();
        let base_url = self
            .config
            .ai_base_url
            .take()
            .unwrap_or_else(|| protocol.default_base_url().to_owned());
        let mut provider = AiProvider::new(name.clone(), protocol, base_url);
        provider.api_key = self.config.ai_api_key.take();
        provider.key_reference = self.config.ai_key_reference.take();
        provider.headers = std::mem::take(&mut self.config.ai_headers);
        provider.context_windows = std::mem::take(&mut self.config.ai_context_windows);
        provider.model = self.config.ai_model.take();
        provider.models.extend(provider.model.clone());
        if let Some(effort) = self.config.ai_reasoning_effort.take()
            && let Some(model) = &provider.model
            && !effort.trim().is_empty()
        {
            provider
                .imported_efforts
                .insert(model.clone(), effort.trim().to_owned());
        }
        if let Some(level) = self.config.ai_thinking.take() {
            provider.select_thinking(level);
        }
        self.config.ai_provider = Some(name);
        self.config.ai_providers.push(provider);
    }

    pub(in crate::app) fn delete_ai_provider(&mut self) {
        let Some(current) = self.ai_settings_service().provider.map(|p| p.name.clone()) else {
            return;
        };
        let Some(index) = self
            .config
            .ai_providers
            .iter()
            .position(|p| p.name == current)
        else {
            return;
        };
        let removed = self.config.ai_providers.remove(index);
        self.settings.ai_provider = self
            .config
            .ai_providers
            .get(index)
            .or_else(|| self.config.ai_providers.last())
            .map(|p| p.name.clone());
        if self.config.ai_provider.as_ref() == Some(&current) {
            self.config.ai_provider = self.config.ai_providers.first().map(|p| p.name.clone());
        }
        self.settings
            .model_reads
            .retain(|_, target| target.provider.as_ref() != Some(&current));
        for pending in self.settings.key_writes.values_mut() {
            if pending.target.provider.as_ref() == Some(&current) {
                pending.superseded = true;
            }
        }
        self.refresh_ai_settings_rows();
        self.refresh_agent_provider_usage();
        self.save_config();
        self.forget_unused_ai_key(removed.key_reference);
        self.request_redraw();
    }

    pub(super) fn add_ai_model(&mut self, model: String) {
        if let Some(provider) = self.ai_settings_provider_mut() {
            if !provider.models.contains(&model) {
                provider.models.push(model.clone());
            }
            provider.select_model(Some(model));
            self.refresh_ai_settings_rows();
            self.refresh_agent_provider_usage();
            self.save_config();
            self.request_redraw();
        }
    }

    pub(in crate::app) fn select_ai_settings_model(&mut self, index: usize) {
        let Some(model) = self.ai_settings_service().models().get(index).cloned() else {
            return;
        };
        if let Some(provider) = self.ai_settings_provider_mut() {
            provider.select_model(Some(model));
            self.refresh_agent_provider_usage();
            self.save_config();
            self.request_redraw();
        }
    }

    pub(in crate::app) fn remove_ai_model(&mut self) {
        let Some(provider) = self.ai_settings_provider_mut() else {
            return;
        };
        let Some(model) = provider.model.clone() else {
            return;
        };
        provider.models.retain(|id| id != &model);
        provider.select_model(provider.models.first().cloned());
        provider.model_efforts.remove(&model);
        provider.imported_efforts.remove(&model);
        provider.model_thinking.remove(&model);
        provider.reported_thinking.remove(&model);
        provider.context_windows.remove(&model);
        provider.reported_windows.remove(&model);
        if provider.model.is_none() {
            self.settings.selected = Setting::AiModelAdd;
        }
        self.refresh_ai_settings_rows();
        self.refresh_agent_provider_usage();
        self.save_config();
        self.request_redraw();
    }

    pub(in crate::app) fn set_ai_settings_thinking(&mut self, level: ThinkingLevel) {
        if !self.ai_settings_levels().contains(&level) {
            return;
        }
        if let Some(provider) = self.ai_settings_provider_mut() {
            provider.select_thinking(level);
        } else {
            self.config.ai_thinking = Some(level);
        }
        self.refresh_agent_provider_usage();
        self.save_config();
        self.request_redraw();
    }

    pub(super) fn set_ai_thinking_profile(
        &mut self,
        value: Option<String>,
    ) -> Result<(), &'static str> {
        let Some(provider) = self.ai_settings_provider_mut() else {
            return Ok(());
        };
        let Some(model) = provider.model.clone() else {
            return Ok(());
        };
        if let Some(value) = value {
            let profile = ModelThinking::parse(&value, provider.protocol)
                .ok_or_else(|| t!("settings-ai-thinking-profile-invalid"))?;
            provider.model_thinking.insert(model, profile);
        } else {
            provider.model_thinking.remove(&model);
        }
        self.refresh_agent_provider_usage();
        self.save_config();
        self.request_redraw();
        Ok(())
    }

    /// Read the model catalog using credentials belonging to the selected service.
    pub(in crate::app) fn fetch_ai_models(&mut self) {
        let service = self.ai_settings_service();
        if service.provider.is_none() || self.ai_settings_loading() {
            return;
        }
        let Some(proxy) = self.link.proxy.clone() else {
            return;
        };
        let target = ServiceTarget::new(service);
        let mut endpoint = service_endpoint_for(service);
        let reference = target.reference.clone();
        static NEXT_READ: AtomicU64 = AtomicU64::new(1);
        let ticket = NEXT_READ.fetch_add(1, Ordering::Relaxed);
        let job = move || {
            let cancel = winc_editor::shell::Cancel::default();
            let result = crate::credentials::unlock_ai_key(&mut endpoint, reference.as_deref())
                .and_then(|()| {
                    fetch_endpoint_catalog(&endpoint, crate::web::curl(), &cancel).map_err(
                        |error| match error {
                            winc_editor::ai::AiError::Status(code, _) => format!("HTTP {code}"),
                            winc_editor::ai::AiError::Empty => {
                                t!("settings-ai-fetch-empty").to_owned()
                            }
                            winc_editor::ai::AiError::Send(_)
                            | winc_editor::ai::AiError::Incomplete => {
                                t!("settings-ai-fetch-unavailable").to_owned()
                            }
                        },
                    )
                });
            let _ = proxy.send_event(UserEvent::AiModels(ticket, result));
        };
        match std::thread::Builder::new()
            .name("winc-ai-models".into())
            .spawn(job)
        {
            Ok(_) => {
                self.settings.model_reads.insert(ticket, target);
            }
            Err(error) => self.notify(NoticeKind::Warning, error.to_string()),
        }
        self.request_redraw();
    }

    pub(in crate::app) fn ai_models_fetched(
        &mut self,
        ticket: u64,
        result: Result<Vec<ModelInfo>, String>,
    ) {
        let Some(target) = self.settings.model_reads.remove(&ticket) else {
            return;
        };
        if !target.still_matches(&self.config) {
            self.request_redraw();
            return;
        }
        let Some(provider) = self
            .config
            .ai_providers
            .iter_mut()
            .find(|p| Some(&p.name) == target.provider.as_ref())
        else {
            return;
        };
        match result {
            Ok(models) => {
                let mut known = provider
                    .models
                    .iter()
                    .cloned()
                    .collect::<std::collections::BTreeSet<_>>();
                for model in models {
                    if let Some(n) = model.context_window {
                        provider.reported_windows.insert(model.id.clone(), n);
                    } else {
                        provider.reported_windows.remove(&model.id);
                    }
                    if let Some(profile) = model.thinking {
                        provider.reported_thinking.insert(model.id.clone(), profile);
                    } else {
                        provider.reported_thinking.remove(&model.id);
                    }
                    known.insert(model.id);
                }
                provider.models = known.into_iter().collect();
                if provider.model.is_none() {
                    provider.select_model(provider.models.first().cloned());
                }
                self.refresh_ai_settings_rows();
                self.refresh_agent_provider_usage();
                self.save_config();
            }
            Err(error) => self.notify(
                NoticeKind::Warning,
                t!("settings-ai-fetch-failed", error = error.as_str()),
            ),
        }
        self.request_redraw();
    }
}

#[cfg(test)]
#[test]
fn a_catalog_updates_its_own_provider_and_ignores_stale_credentials() {
    let config = Config {
        ai_model: Some("legacy-model".into()),
        ai_api_key: Some("legacy-key".into()),
        ai_thinking: Some(ThinkingLevel::Medium),
        ..Config::default()
    };
    let mut app = App::for_test(winc_editor::Editor::default(), config);
    app.add_ai_provider("Other".into()).unwrap();
    assert_eq!(app.ai_settings_service().key(), None);
    let original = app.agent_service().unwrap();
    assert_eq!(original.key(), Some("legacy-key"));
    assert_eq!(original.model(), Some("legacy-model"));
    assert_eq!(original.thinking_level(), ThinkingLevel::Medium);

    let target = ServiceTarget::new(app.ai_settings_service());
    app.settings.model_reads.insert(1, target);
    app.select_ai_provider(0);
    app.ai_models_fetched(
        1,
        Ok(vec![ModelInfo {
            id: "gpt-5.4".into(),
            context_window: Some(30_000),
            thinking: Some(
                ModelThinking::parse(
                    "effort: low,xhigh",
                    winc_config::AiProtocol::ChatCompletions,
                )
                .unwrap(),
            ),
        }]),
    );
    assert_eq!(app.ai_settings_service().model(), Some("legacy-model"));
    assert_eq!(app.agent_models(), ["legacy-model"]);
    app.select_ai_provider(1);
    assert_eq!(app.ai_settings_service().context_window(), Some(30_000));
    assert_eq!(
        app.ai_settings_levels(),
        [
            ThinkingLevel::Default,
            ThinkingLevel::Low,
            ThinkingLevel::XHigh
        ]
    );

    let target = ServiceTarget::new(app.ai_settings_service());
    app.settings.model_reads.insert(2, target);
    app.ai_settings_provider_mut().unwrap().api_key = Some("new-test-key".into());
    app.ai_models_fetched(
        2,
        Ok(vec![ModelInfo {
            id: "stale-model".into(),
            context_window: None,
            thinking: None,
        }]),
    );
    assert_eq!(app.ai_settings_service().models(), ["gpt-5.4"]);
}
