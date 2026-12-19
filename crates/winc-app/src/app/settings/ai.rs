//! Edit provider credentials and catalogs independently of the current project's binding.

mod discovery;
pub(super) use discovery::DiscoveryMiss;

use super::*;
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicU64, Ordering};
use winc_config::{AiProvider, AiService, ModelThinking, ThinkingLevel};
use winc_editor::ai::{Endpoint, ModelInfo, fetch_endpoint_catalog, service_endpoint_for};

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
    from_draft: bool,
    saved: std::sync::mpsc::Receiver<Result<String, String>>,
}

#[derive(Debug)]
pub(super) struct ProviderDraft {
    id: u64,
    pub(super) provider: AiProvider,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct CatalogRead {
    target: ServiceTarget,
    draft: Option<u64>,
    /// Automatic reads fill missing capabilities only for this exact model ID.
    lookup_model: Option<String>,
}

fn read_catalog(mut endpoint: Endpoint, reference: Option<&str>) -> Result<Vec<ModelInfo>, String> {
    let cancel = winc_editor::shell::Cancel::default();
    crate::credentials::unlock_ai_key(&mut endpoint, reference)?;
    fetch_endpoint_catalog(&endpoint, crate::web::isolated_curl(), &cancel).map_err(|error| {
        match error {
            winc_editor::ai::AiError::Status(code, _) => format!("HTTP {code}"),
            winc_editor::ai::AiError::Empty => t!("settings-ai-fetch-empty").to_owned(),
            winc_editor::ai::AiError::Send(_) | winc_editor::ai::AiError::Incomplete => {
                t!("settings-ai-fetch-unavailable").to_owned()
            }
        }
    })
}

impl App {
    pub(crate) fn set_ai_settings_project(&mut self, project: Option<PathBuf>) {
        if self.settings.ai_project != project {
            self.settings.ai_project = project;
            self.settings.cache = None;
            self.request_redraw();
        }
    }

    pub(in crate::app) fn ai_project_path(&self) -> Option<&std::path::Path> {
        if self.is_settings_window() {
            self.settings.ai_project.as_deref()
        } else {
            self.session_path()
        }
    }

    pub(crate) fn ai_settings_service(&self) -> AiService<'_> {
        if let Some(draft) = &self.settings.ai_draft {
            return self.config.ai_provider_service(&draft.provider);
        }
        self.settings
            .ai_provider
            .as_deref()
            .and_then(|name| self.config.ai_named_service(name))
            .unwrap_or_else(|| self.config.ai_default_service())
    }

    pub(super) fn ai_settings_provider_mut(&mut self) -> Option<&mut AiProvider> {
        if let Some(draft) = &mut self.settings.ai_draft {
            return Some(&mut draft.provider);
        }
        let name = self.settings.ai_provider.as_deref()?;
        self.config.ai_providers.iter_mut().find(|p| p.name == name)
    }

    pub(crate) fn ai_catalog_model(&self) -> Option<AiService<'_>> {
        self.ai_settings_service()
            .for_model(self.settings.ai_model.as_deref()?)
    }

    pub(in crate::app) fn ai_settings_draft_id(&self) -> Option<u64> {
        self.settings.ai_draft.as_ref().map(|draft| draft.id)
    }

    pub(crate) fn ai_catalog_model_value(&self, setting: Setting) -> Option<String> {
        let service = self.ai_catalog_model()?;
        let model = service.model()?;
        let provider = service.provider?;
        match setting {
            Setting::AiModelContext => provider.context_windows.get(model).map(ToString::to_string),
            Setting::AiThinkingProfile => {
                provider.model_thinking.get(model).map(ToString::to_string)
            }
            _ => None,
        }
    }

    pub(crate) fn ai_model_status(&self, model: &str) -> Option<&'static str> {
        let service = self.ai_settings_service();
        if service.model() != Some(model) {
            return None;
        }
        Some(
            if self.settings.ai_draft.is_none()
                && service.provider.map(|p| p.name.as_str()) == self.agent_provider_name()
                && self.agent_model() == Some(model)
            {
                t!("settings-ai-model-using")
            } else {
                t!("settings-ai-model-selected")
            },
        )
    }

    /// The display value includes discovery, but the edit field only holds explicit overrides.
    pub(crate) fn ai_model_context_summary(&self) -> Option<String> {
        let (tokens, source) = self.ai_catalog_model()?.context_window_info()?;
        if source == winc_config::ContextWindowSource::Manual {
            return Some(tokens.to_string());
        }
        let limit = crate::layout::agent::window_text(tokens);
        Some(t!(
            "settings-ai-model-context-detected",
            limit = limit.as_str()
        ))
    }

    /// Keep detected values separate from the editable, manual overrides.
    pub(crate) fn ai_model_details(&self, setting: Setting) -> Option<String> {
        use winc_config::{ContextWindowSource, ThinkingSource};
        if !matches!(
            setting,
            Setting::AiThinkingProfile | Setting::AiModelContext
        ) {
            return None;
        }
        let service = self.ai_catalog_model()?;
        let source_line = |source: &str| t!("settings-ai-detection-source", source = source);
        if setting == Setting::AiModelContext {
            return Some(source_line(
                match service.context_window_info().map(|(_, source)| source) {
                    Some(ContextWindowSource::Manual) => t!("agent-context-manual"),
                    Some(ContextWindowSource::Provider) => t!("agent-context-catalog"),
                    Some(ContextWindowSource::Model) => t!("agent-context-spec"),
                    None => t!("agent-context-unknown"),
                },
            ));
        }
        let (profile, source) = service.thinking_profile_info();
        let origin = source_line(match source {
            ThinkingSource::Manual => t!("agent-context-manual"),
            ThinkingSource::Provider => t!("agent-context-catalog"),
            ThinkingSource::Model => t!("agent-context-spec"),
            ThinkingSource::Legacy => t!("settings-ai-detection-legacy"),
            ThinkingSource::Unknown => t!("settings-ai-detection-unknown"),
        });
        let levels = profile
            .levels()
            .skip(1)
            .map(crate::layout::thinking_label)
            .collect::<Vec<_>>();
        let detail = if levels.is_empty() {
            if source == ThinkingSource::Unknown {
                t!("settings-ai-detection-hint").to_owned()
            } else {
                t!("settings-ai-thinking-service-default").to_owned()
            }
        } else {
            let levels = levels.join(" · ");
            t!("settings-ai-detection-levels", levels = levels.as_str())
        };
        Some(format!("{origin}\n{detail}"))
    }

    pub(crate) fn ai_thinking_profile_value(&self) -> String {
        if let Some(value) = self.ai_catalog_model_value(Setting::AiThinkingProfile) {
            return value;
        }
        let count = self
            .ai_catalog_model()
            .map_or(0, |model| model.thinking_profile().levels().skip(1).count());
        if count == 0 {
            t!("settings-ai-thinking-profile-unavailable").to_owned()
        } else {
            t!("settings-ai-thinking-profile-detected", count = count)
        }
    }

    pub(in crate::app) fn ai_settings_levels(&self) -> Vec<ThinkingLevel> {
        self.ai_catalog_model()
            .unwrap_or_else(|| self.ai_settings_service())
            .thinking_profile()
            .levels()
            .collect()
    }

    fn ai_catalog_read(&self) -> CatalogRead {
        let draft = self.settings.ai_draft.as_ref().map(|draft| draft.id);
        let mut target = ServiceTarget::new(self.ai_settings_service());
        if draft.is_some() {
            target.provider = None;
        }
        CatalogRead {
            target,
            draft,
            lookup_model: None,
        }
    }

    pub(crate) fn ai_settings_loading(&self) -> bool {
        if self.settings.model_reads.is_empty() {
            return false;
        }
        let current = self.ai_catalog_read();
        self.settings
            .model_reads
            .values()
            .any(|read| read == &current)
    }

    pub(super) fn save_ai_setting_key(&mut self, value: Option<String>) {
        self.settings_cancel_field();
        if let Some(draft) = &mut self.settings.ai_draft {
            if draft.provider.api_key != value {
                draft.provider.clear_reported_capabilities();
            }
            draft.provider.api_key = value;
            self.request_redraw();
            return;
        }
        self.write_ai_key(value, false);
    }

    fn write_ai_key(&mut self, value: Option<String>, from_draft: bool) {
        let target = ServiceTarget::new(self.ai_settings_service());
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
            .retain(|_, read| read.draft.is_some() || read.target.provider != target.provider);
        let Some(secret) = value else {
            self.install_ai_key(target, None, false);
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
                from_draft,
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
            Ok(reference) => self.install_ai_key(job.target, Some(reference), job.from_draft),
            Err(error) => self.notify(NoticeKind::Error, error),
        }
        self.request_redraw();
    }

    fn install_ai_key(
        &mut self,
        target: ServiceTarget,
        reference: Option<String>,
        from_draft: bool,
    ) {
        if let Some(name) = &target.provider {
            let Some(provider) = self
                .config
                .ai_providers
                .iter_mut()
                .find(|p| p.name == *name)
            else {
                return;
            };
            // A just-created provider was already queried using the draft key.
            if !from_draft && (provider.api_key.is_some() || provider.key_reference != reference) {
                provider.clear_reported_capabilities();
                self.settings
                    .discovery_misses
                    .retain(|miss| miss.provider != *name);
            }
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

    /// Open the named service's connection and catalog.
    pub(in crate::app) fn open_ai_provider(&mut self, name: &str) {
        if self.config.ai_named_service(name).is_none() {
            return;
        }
        self.clear_ai_provider_editor();
        self.settings.ai_provider = Some(name.to_owned());
        self.settings.selected = Setting::AiProviderBack;
        self.settings.search.set_text("");
        self.settings.before_search = None;
        self.settings.scroll = 0.0;
        self.refresh_ai_settings_rows();
        self.request_redraw();
    }

    pub(super) fn begin_ai_provider(&mut self) {
        self.clear_ai_provider_editor();
        static NEXT_DRAFT: AtomicU64 = AtomicU64::new(1);
        let protocol = winc_config::AiProtocol::default();
        self.settings.ai_draft = Some(ProviderDraft {
            id: NEXT_DRAFT.fetch_add(1, Ordering::Relaxed),
            provider: AiProvider::new(
                String::new(),
                protocol,
                protocol.default_base_url().to_owned(),
            ),
        });
        self.settings.scroll = 0.0;
        self.refresh_ai_settings_rows();
        self.settings_start_editing(Setting::AiProviderName);
    }

    pub(super) fn clear_ai_provider_editor(&mut self) {
        if let Some(draft) = self.settings.ai_draft.take() {
            self.settings
                .model_reads
                .retain(|_, read| read.draft != Some(draft.id));
        }
        self.settings.ai_provider = None;
        self.settings.ai_model = None;
    }

    pub(super) fn show_ai_providers(&mut self) {
        let selected = self
            .settings
            .ai_provider
            .as_deref()
            .filter(|name| self.config.ai_named_service(name).is_some())
            .map_or(Setting::AiProviderAdd, |name| {
                Setting::AiProviderItem(crate::layout::kept(name))
            });
        self.clear_ai_provider_editor();
        self.settings.selected = selected;
        self.settings.scroll = 0.0;
        self.settings.error = None;
        self.refresh_ai_settings_rows();
        if matches!(selected, Setting::AiProviderItem(_)) {
            self.settings_scroll_into_view();
        }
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
        if let Some(path) = self.ai_project_path() {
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

    pub(super) fn create_ai_provider(&mut self) {
        let Some(draft) = &self.settings.ai_draft else {
            return;
        };
        let name = draft.provider.name.clone();
        let error = if name.is_empty() {
            Some(t!("settings-ai-provider-name-required"))
        } else if self.config.ai_named_service(&name).is_some() {
            Some(t!("settings-ai-provider-name-used"))
        } else {
            None
        };
        if let Some(error) = error {
            self.settings_start_editing(Setting::AiProviderName);
            self.settings.error = Some((Setting::AiProviderName, error.to_owned()));
            self.settings_scroll_into_view();
            self.request_redraw();
            return;
        }
        let draft = self.settings.ai_draft.take().unwrap();
        self.settings
            .model_reads
            .retain(|_, read| read.draft != Some(draft.id));
        let mut provider = draft.provider;
        let secret = provider.api_key.take();
        if self.config.ai_providers.is_empty() && self.has_legacy_ai_service() {
            self.migrate_ai_provider(&name);
        }
        self.config.ai_providers.push(provider);
        self.open_ai_provider(&name);
        self.save_ai_editor();
        if secret.is_some() {
            self.write_ai_key(secret, true);
        }
    }

    pub(super) fn save_ai_editor(&mut self) {
        self.refresh_ai_settings_rows();
        if self.settings.ai_draft.is_none() {
            if let Some(name) = &self.settings.ai_provider {
                self.settings
                    .discovery_misses
                    .retain(|miss| &miss.provider != name);
            }
            self.refresh_agent_provider_usage();
            self.save_config();
        }
        self.request_redraw();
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
        let Some(current) = self.settings.ai_provider.clone() else {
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
        self.settings
            .discovery_misses
            .retain(|miss| miss.provider != current);
        if self.config.ai_provider.as_ref() == Some(&current) {
            self.config.ai_provider = self.config.ai_providers.first().map(|p| p.name.clone());
        }
        self.settings
            .model_reads
            .retain(|_, read| read.target.provider.as_ref() != Some(&current));
        for pending in self.settings.key_writes.values_mut() {
            if pending.target.provider.as_ref() == Some(&current) {
                pending.superseded = true;
            }
        }
        self.show_ai_providers();
        self.save_ai_editor();
        self.forget_unused_ai_key(removed.key_reference);
    }

    pub(super) fn add_ai_model(&mut self, model: String) {
        if let Some(provider) = self.ai_settings_provider_mut() {
            if !provider.models.contains(&model) {
                provider.models.push(model.clone());
            }
            if provider.model.is_none() {
                provider.select_model(Some(model.clone()));
            }
            self.settings.ai_model = Some(model);
            self.save_ai_editor();
            if let Some(i) = self.settings.listed.ai_model {
                self.settings.selected = Setting::AiModelItem(i);
                self.settings_scroll_into_view();
            }
        }
    }

    pub(super) fn toggle_ai_catalog_model(&mut self, index: usize) {
        let Some(model) = self.settings.listed.ai_models.get(index) else {
            return;
        };
        self.settings.ai_model =
            (self.settings.ai_model.as_ref() != Some(model)).then(|| model.clone());
        if self.settings_searching() {
            self.settings.search.set_text("");
            self.settings.before_search = None;
        }
        self.settings.selected = Setting::AiModelItem(index);
        self.settings.error = None;
        self.refresh_ai_settings_rows();
        let max = self.settings_layout().max_scroll();
        self.settings.scroll = self.settings.scroll.min(max);
        self.settings_scroll_into_view();
        self.request_redraw();
    }

    pub(in crate::app) fn ai_role_inherit(role: &str) -> &'static str {
        if role == "default" {
            t!("settings-ai-follow-chat")
        } else {
            t!("settings-ai-follow-default")
        }
    }

    pub(in crate::app) fn ai_role_model(&self, role: &str) -> Option<&str> {
        let service = self.ai_settings_service();
        let model = service.provider?.agent_roles.get(role)?;
        service.for_model(model).map(|_| model.as_str())
    }

    pub(in crate::app) fn select_ai_role_model(&mut self, role: &str, model: Option<&str>) {
        if !self.settings.listed.ai_roles.contains(&role)
            || model.is_some_and(|id| self.ai_settings_service().for_model(id).is_none())
        {
            return;
        }
        if let Some(provider) = self.ai_settings_provider_mut() {
            if let Some(model) = model {
                provider
                    .agent_roles
                    .insert(role.to_owned(), model.to_owned());
            } else {
                provider.agent_roles.remove(role);
            }
            self.save_ai_editor();
        }
    }

    pub(in crate::app) fn select_ai_settings_model(&mut self, index: usize) {
        let Some(model) = self.ai_settings_service().models().get(index).cloned() else {
            return;
        };
        if let Some(provider) = self.ai_settings_provider_mut() {
            provider.select_model(Some(model));
            self.save_ai_editor();
        }
    }

    pub(in crate::app) fn remove_ai_model(&mut self) {
        let Some(model) = self.settings.ai_model.take() else {
            return;
        };
        let Some(provider) = self.ai_settings_provider_mut() else {
            return;
        };
        provider.models.retain(|id| id != &model);
        if provider.model.as_ref() == Some(&model) {
            provider.select_model(provider.models.first().cloned());
        }
        provider.agent_roles.retain(|_, id| id != &model);
        provider.model_efforts.remove(&model);
        provider.imported_efforts.remove(&model);
        provider.model_thinking.remove(&model);
        provider.reported_vision.remove(&model);
        provider.reported_thinking.remove(&model);
        provider.context_windows.remove(&model);
        provider.reported_windows.remove(&model);
        let old = self.settings.listed.ai_model.unwrap_or_default();
        self.save_ai_editor();
        self.settings.selected = if self.settings.listed.ai_models.is_empty() {
            Setting::AiModelAdd
        } else {
            Setting::AiModelItem(old.min(self.settings.listed.ai_models.len() - 1))
        };
        self.settings_scroll_into_view();
    }

    pub(in crate::app) fn set_ai_settings_thinking(&mut self, level: ThinkingLevel) {
        if !self.ai_settings_levels().contains(&level) {
            return;
        }
        let model = self.settings.ai_model.clone();
        if let Some(provider) = self.ai_settings_provider_mut() {
            if let Some(model) = model {
                provider.set_model_thinking(&model, level);
            }
        } else {
            self.config.ai_thinking = Some(level);
        }
        self.save_ai_editor();
    }

    pub(super) fn set_ai_thinking_profile(
        &mut self,
        value: Option<String>,
    ) -> Result<(), &'static str> {
        let Some(model) = self.settings.ai_model.clone() else {
            return Ok(());
        };
        let Some(provider) = self.ai_settings_provider_mut() else {
            return Ok(());
        };
        if let Some(value) = value {
            let profile = ModelThinking::parse(&value, provider.protocol)
                .ok_or_else(|| t!("settings-ai-thinking-profile-invalid"))?;
            provider.model_thinking.insert(model, profile);
        } else {
            provider.model_thinking.remove(&model);
        }
        self.save_ai_editor();
        Ok(())
    }

    pub(super) fn set_ai_model_context(
        &mut self,
        value: Option<String>,
    ) -> Result<(), &'static str> {
        let limit = value
            .as_deref()
            .map(|value| {
                value
                    .parse::<u32>()
                    .ok()
                    .filter(|&limit| limit > 0)
                    .ok_or_else(|| t!("settings-ai-model-context-invalid"))
            })
            .transpose()?;
        let Some(model) = self.settings.ai_model.clone() else {
            return Ok(());
        };
        let Some(provider) = self.ai_settings_provider_mut() else {
            return Ok(());
        };
        if let Some(limit) = limit {
            provider.context_windows.insert(model, limit);
        } else {
            provider.context_windows.remove(&model);
        }
        if self.settings.ai_draft.is_none() {
            self.save_agent_window();
        } else {
            self.request_redraw();
        }
        Ok(())
    }

    /// Read the model catalog using credentials belonging to the selected service.
    pub(in crate::app) fn fetch_ai_models(&mut self) {
        let service = self.ai_settings_service();
        if service.provider.is_none() || self.ai_settings_loading() {
            return;
        }
        let read = self.ai_catalog_read();
        let endpoint = service_endpoint_for(service);
        // Explicit refresh supersedes a background lookup on the same connection.
        self.settings
            .model_reads
            .retain(|_, old| old.lookup_model.is_none() || old.target != read.target);
        self.start_catalog_read(read, endpoint);
    }

    fn start_catalog_read(&mut self, read: CatalogRead, endpoint: Endpoint) {
        let Some(proxy) = self.link.proxy.clone() else {
            return;
        };
        let reference = read.target.reference.clone();
        static NEXT_READ: AtomicU64 = AtomicU64::new(1);
        let ticket = NEXT_READ.fetch_add(1, Ordering::Relaxed);
        let job = move || {
            let result = read_catalog(endpoint, reference.as_deref());
            let _ = proxy.send_event(UserEvent::AiModels(ticket, result));
        };
        match std::thread::Builder::new()
            .name("winc-ai-models".into())
            .spawn(job)
        {
            Ok(_) => {
                self.settings.model_reads.insert(ticket, read);
            }
            Err(_) if read.lookup_model.is_some() => self.finish_model_lookup(read, Vec::new()),
            Err(error) => self.notify(NoticeKind::Warning, error.to_string()),
        }
        self.request_redraw();
    }

    pub(in crate::app) fn ai_models_fetched(
        &mut self,
        ticket: u64,
        result: Result<Vec<ModelInfo>, String>,
    ) {
        let Some(read) = self.settings.model_reads.remove(&ticket) else {
            return;
        };
        if read.lookup_model.is_some() {
            // A model switch mid-request may have queued a lookup on the same provider.
            self.request_redraw();
            self.finish_model_lookup(read, result.unwrap_or_default());
            return;
        }
        let draft = read.draft.is_some();
        let provider = if draft && read == self.ai_catalog_read() {
            self.settings
                .ai_draft
                .as_mut()
                .map(|draft| &mut draft.provider)
        } else if !draft && read.target.still_matches(&self.config) {
            self.config
                .ai_providers
                .iter_mut()
                .find(|p| Some(&p.name) == read.target.provider.as_ref())
        } else {
            None
        };
        let Some(provider) = provider else {
            self.request_redraw();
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
                    if let Some(vision) = model.vision {
                        provider.reported_vision.insert(model.id.clone(), vision);
                    } else {
                        provider.reported_vision.remove(&model.id);
                    }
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
                    if known.insert(model.id.clone()) {
                        provider.models.push(model.id);
                    }
                }
                if provider.model.is_none() {
                    provider.select_model(provider.models.first().cloned());
                }
                self.refresh_ai_settings_rows();
                if !draft {
                    self.refresh_agent_provider_usage();
                    self.save_config();
                }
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
    app.begin_ai_provider();
    app.edit_field(|field| field.insert("Other"));
    app.settings_commit_field();
    app.create_ai_provider();
    assert_eq!(app.ai_settings_service().key(), None);
    let original = app.agent_service().unwrap();
    assert_eq!(original.key(), Some("legacy-key"));
    assert_eq!(original.model(), Some("legacy-model"));
    assert_eq!(original.thinking_level(), ThinkingLevel::Medium);

    let target = app.ai_catalog_read();
    app.settings.model_reads.insert(1, target);
    let legacy = app.config.ai_providers[0].name.clone();
    app.open_ai_provider(&legacy);
    app.ai_models_fetched(
        1,
        Ok(vec![ModelInfo {
            vision: Some(false),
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
    app.open_ai_provider("Other");
    assert_eq!(app.ai_settings_service().context_window(), Some(30_000));
    assert_eq!(app.ai_settings_service().accepts_images(), Some(false));
    assert_eq!(app.agent_service().unwrap().accepts_images(), None);
    assert_eq!(
        app.ai_settings_levels(),
        [
            ThinkingLevel::Default,
            ThinkingLevel::Low,
            ThinkingLevel::XHigh
        ]
    );

    let target = app.ai_catalog_read();
    app.settings.model_reads.insert(2, target);
    app.ai_settings_provider_mut().unwrap().api_key = Some("new-test-key".into());
    app.ai_models_fetched(
        2,
        Ok(vec![ModelInfo {
            vision: None,
            id: "stale-model".into(),
            context_window: None,
            thinking: None,
        }]),
    );
    assert_eq!(app.ai_settings_service().models(), ["gpt-5.4"]);
    app.set_ai_protocol(winc_config::AiProtocol::Messages);
    assert_eq!(app.ai_settings_service().accepts_images(), None);
}

#[cfg(test)]
#[test]
fn a_cancelled_provider_draft_cannot_import_into_a_later_draft() {
    let mut app = App::for_test(winc_editor::Editor::default(), Config::default());
    app.begin_ai_provider();
    let pending = app.ai_catalog_read();
    app.settings.model_reads.insert(1, pending);
    app.show_ai_providers();
    app.begin_ai_provider();
    app.ai_models_fetched(
        1,
        Ok(vec![ModelInfo {
            vision: None,
            id: "old-model".into(),
            context_window: None,
            thinking: None,
        }]),
    );
    assert!(app.ai_settings_service().models().is_empty());
    let pending = app.ai_catalog_read();
    app.settings.model_reads.insert(2, pending);
    app.ai_models_fetched(
        2,
        Ok(vec![ModelInfo {
            vision: None,
            id: "new-model".into(),
            context_window: Some(12345),
            thinking: None,
        }]),
    );
    assert_eq!(app.ai_settings_service().models(), ["new-model"]);
    assert_eq!(app.ai_settings_service().context_window(), Some(12345));
    assert!(app.config.ai_providers.is_empty());
}
