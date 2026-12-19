//! Selected AI providers, wire protocols and their model settings.
use super::*;

mod context;
mod thinking;
pub use context::ContextWindowSource;
pub use thinking::{ModelThinking, ThinkingKind, ThinkingLevel, ThinkingRequest, ThinkingSource};

/// 一个模型供应商：接口协议、地址、密钥和可选的模型列表。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiProvider {
    /// 显示名称，同时用于标识；同一份配置中不重名。
    pub name: String,
    /// 接口协议。
    pub protocol: AiProtocol,
    /// 接口地址，包含版本路径（如 `/v1`）。
    pub base_url: String,
    /// 接口的密钥；不需要认证时不设置。
    pub api_key: Option<String>,
    /// Opaque reference to the saved API key for this service.
    pub key_reference: Option<String>,
    /// Headers sent only to this provider.
    pub headers: BTreeMap<String, String>,
    /// 可选的模型名单；从供应商获取或手动添加。
    pub models: Vec<String>,
    /// Role names mapped to models on this service for delegated agent tasks.
    pub agent_roles: BTreeMap<String, String>,
    /// User-specified token limits take precedence over discovery.
    pub context_windows: BTreeMap<String, u32>,
    /// Model limits advertised when fetching this provider's model list.
    pub reported_windows: BTreeMap<String, u32>,
    /// Input support explicitly advertised by this provider. Missing means unknown.
    pub reported_vision: BTreeMap<String, bool>,
    /// Per-model thinking overrides.
    pub model_thinking: BTreeMap<String, ModelThinking>,
    /// Thinking capabilities advertised by the service.
    pub reported_thinking: BTreeMap<String, ModelThinking>,
    /// Selected effort per model, independent of other models on the same service.
    pub model_efforts: BTreeMap<String, ThinkingLevel>,
    /// Provider-defined effort values imported from Winc's single-service settings.
    pub imported_efforts: BTreeMap<String, String>,
    /// 这个供应商上次使用的模型。
    pub model: Option<String>,
    /// Legacy selected effort for the previously selected model.
    pub thinking: Option<ThinkingLevel>,
}

impl AiProvider {
    /// 由名称和现有的单项配置创建供应商。
    pub fn new(name: String, protocol: AiProtocol, base_url: String) -> Self {
        Self {
            name,
            protocol,
            base_url,
            api_key: None,
            key_reference: None,
            headers: BTreeMap::new(),
            models: Vec::new(),
            agent_roles: BTreeMap::new(),
            context_windows: BTreeMap::new(),
            reported_windows: BTreeMap::new(),
            reported_vision: BTreeMap::new(),
            model_thinking: BTreeMap::new(),
            reported_thinking: BTreeMap::new(),
            model_efforts: BTreeMap::new(),
            imported_efforts: BTreeMap::new(),
            model: None,
            thinking: None,
        }
    }

    /// Invalidate the catalog when a connection setting changes. Preserve
    /// user overrides and role assignments on this provider.
    pub fn clear_reported_capabilities(&mut self) {
        self.reported_windows.clear();
        self.reported_thinking.clear();
        self.reported_vision.clear();
    }

    /// Keep the old provider-wide preference attached to its original model.
    pub fn select_model(&mut self, model: Option<String>) {
        if self.model != model
            && let Some(level) = self.thinking.take()
            && let Some(previous) = &self.model
        {
            self.model_efforts
                .entry(previous.clone())
                .or_insert(level.legacy());
        }
        self.model = model;
    }

    /// Save a choice for the active model.
    pub fn select_thinking(&mut self, level: ThinkingLevel) {
        if let Some(model) = self.model.clone() {
            self.set_model_thinking(&model, level);
        }
    }

    /// Set the preference for one catalog model independently of the active model.
    pub fn set_model_thinking(&mut self, model: &str, level: ThinkingLevel) {
        self.model_efforts.insert(model.to_owned(), level);
        self.imported_efforts.remove(model);
        if self.model.as_deref() == Some(model) {
            self.thinking = None;
        }
    }
}

/// 调用模型的接口协议：请求的路径、认证的请求头、请求和响应的写法都随协议而定。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AiProtocol {
    /// `POST /chat/completions`，`Authorization: Bearer` 认证。
    #[default]
    ChatCompletions,
    /// `POST /responses`，`Authorization: Bearer` 认证。
    Responses,
    /// `POST /messages`，`x-api-key` 认证。
    Messages,
    /// `POST /interactions`，`x-goog-api-key` 认证。
    Interactions,
}

impl AiProtocol {
    /// 全部取值，按设置菜单中的顺序排列。
    pub const ALL: [Self; 4] = [
        Self::ChatCompletions,
        Self::Responses,
        Self::Messages,
        Self::Interactions,
    ];

    /// 返回配置文件中的写法。
    pub fn key(self) -> &'static str {
        match self {
            Self::ChatCompletions => "chatCompletions",
            Self::Responses => "responses",
            Self::Messages => "messages",
            Self::Interactions => "interactions",
        }
    }

    /// 返回协议的名称，用于设置中的显示。
    pub fn name(self) -> &'static str {
        match self {
            Self::ChatCompletions => "Chat Completions",
            Self::Responses => "Responses",
            Self::Messages => "Messages",
            Self::Interactions => "Interactions",
        }
    }

    /// 返回未设置接口地址时使用的官方地址。
    pub fn default_base_url(self) -> &'static str {
        match self {
            Self::ChatCompletions | Self::Responses => "https://api.openai.com/v1",
            Self::Messages => "https://api.anthropic.com/v1",
            Self::Interactions => "https://generativelanguage.googleapis.com/v1beta",
        }
    }
}

impl Config {
    /// Default service used by older configurations and unbound projects.
    pub fn ai_default_service(&self) -> AiService<'_> {
        AiService {
            config: self,
            provider: self.ai_current_provider(),
            model_override: None,
        }
    }

    /// A named service from the user configuration.
    pub fn ai_named_service(&self, name: &str) -> Option<AiService<'_>> {
        Some(self.ai_provider_service(self.ai_providers.iter().find(|p| p.name == name)?))
    }

    /// Use this configuration's shared AI settings with the supplied provider.
    pub fn ai_provider_service<'a>(&'a self, provider: &'a AiProvider) -> AiService<'a> {
        AiService {
            config: self,
            provider: Some(provider),
            model_override: None,
        }
    }

    /// Explicit provider binding for this project.
    pub fn ai_project_provider(&self, project: Option<&Path>) -> Option<&str> {
        self.ai_project_providers
            .get(project?.to_str()?)
            .map(String::as_str)
    }

    /// Resolve the project binding. A deleted explicit provider leaves the project unconfigured.
    pub fn ai_project_service(&self, project: Option<&Path>) -> Option<AiService<'_>> {
        match self.ai_project_provider(project) {
            Some(name) => self.ai_named_service(name),
            None => Some(self.ai_default_service()),
        }
    }

    pub(super) fn merge_ai_project_providers(
        &self,
        base: &Config,
        saved: &BTreeMap<String, Json>,
    ) -> Option<Json> {
        let mut merged = saved.clone();
        for (path, provider) in &self.ai_project_providers {
            if base.ai_project_providers.get(path) != Some(provider) {
                merged.insert(path.clone(), Json::String(provider.clone()));
            }
        }
        for path in base.ai_project_providers.keys() {
            if !self.ai_project_providers.contains_key(path) {
                merged.remove(path);
            }
        }
        (!merged.is_empty()).then_some(Json::Object(merged))
    }

    /// 正在使用的供应商：按 `ai.provider` 的名称查找，未设置或找不到时用第一项。
    pub fn ai_current_provider(&self) -> Option<&AiProvider> {
        let name = self.ai_provider.as_deref();
        (name.and_then(|name| self.ai_providers.iter().find(|p| p.name == name)))
            .or_else(|| self.ai_providers.first())
    }

    /// 正在使用的供应商的可变引用，规则同 [`Config::ai_current_provider`]。
    pub fn ai_current_provider_mut(&mut self) -> Option<&mut AiProvider> {
        let name = self.ai_provider.clone();
        let index = name
            .and_then(|name| self.ai_providers.iter().position(|p| p.name == name))
            .or(if self.ai_providers.is_empty() {
                None
            } else {
                Some(0)
            })?;
        self.ai_providers.get_mut(index)
    }

    /// Effective headers of the selected service; legacy single-service configurations retain their headers.
    pub fn ai_service_headers(&self) -> &BTreeMap<String, String> {
        self.ai_default_service().headers()
    }

    /// Reference to the current service's system credential, when configured.
    pub fn ai_service_key_reference(&self) -> Option<&str> {
        self.ai_default_service().key_reference()
    }

    /// Model selected in the provider settings.
    pub fn ai_service_model(&self) -> Option<&str> {
        self.ai_default_service().model()
    }

    /// The selected model's effective context window.
    pub fn ai_service_context_window(&self) -> Option<usize> {
        self.ai_default_service().context_window()
    }

    /// Set or clear a context override on the selected service and model.
    pub fn set_ai_context_window(&mut self, limit: Option<u32>) -> bool {
        let Some(model) = self.ai_service_model().map(str::to_owned) else {
            return false;
        };
        let limits = match self.ai_current_provider_mut() {
            Some(p) => &mut p.context_windows,
            None => &mut self.ai_context_windows,
        };
        if let Some(limit) = limit.filter(|n| *n > 0) {
            limits.insert(model, limit);
        } else {
            limits.remove(&model);
        }
        true
    }

    /// Reasoning effort selected in the provider settings.
    pub fn ai_service_thinking(&self) -> ThinkingLevel {
        self.ai_default_service().thinking_level()
    }

    /// Update headers for the same service that will receive the next request.
    pub fn set_ai_service_headers(&mut self, headers: BTreeMap<String, String>) {
        match self.ai_current_provider_mut() {
            Some(provider) => provider.headers = headers,
            None => self.ai_headers = headers,
        }
    }
}

/// Settings and credentials from the same service.
#[derive(Clone, Copy)]
pub struct AiService<'a> {
    /// User settings shared by services, and the legacy single service when applicable.
    pub config: &'a Config,
    /// The named provider, if this service uses provider-based configuration.
    pub provider: Option<&'a AiProvider>,
    model_override: Option<&'a str>,
}

impl<'a> AiService<'a> {
    /// The provider's request protocol.
    pub fn protocol(self) -> AiProtocol {
        self.provider.map_or_else(
            || self.config.ai_protocol.unwrap_or_default(),
            |p| p.protocol,
        )
    }

    /// The selected model ID.
    pub fn model(self) -> Option<&'a str> {
        self.model_override.or_else(|| {
            self.provider
                .map_or_else(|| self.config.ai_model.as_deref(), |p| p.model.as_deref())
        })
    }

    /// Image input capability for this exact provider and model, if advertised.
    pub fn accepts_images(self) -> Option<bool> {
        self.provider?.reported_vision.get(self.model()?).copied()
    }

    /// Resolve a model available on the same service without changing the selection.
    pub fn for_model(self, model: &'a str) -> Option<Self> {
        (!model.is_empty()
            && (self.model() == Some(model)
                || self
                    .provider
                    .is_some_and(|p| p.models.iter().any(|id| id == model))))
        .then_some(Self {
            model_override: Some(model),
            ..self
        })
    }

    /// Models available on this service.
    pub fn models(self) -> Vec<String> {
        let mut models = self.provider.map_or_else(Vec::new, |p| p.models.clone());
        if let Some(model) = self.model()
            && !models.iter().any(|id| id == model)
        {
            models.push(model.to_owned());
        }
        models
    }

    /// The configured API base URL, if set.
    pub fn base_url(self) -> Option<&'a str> {
        self.provider.map_or_else(
            || self.config.ai_base_url.as_deref(),
            |p| Some(p.base_url.as_str()),
        )
    }

    /// The inline API key, if the user still uses one.
    pub fn key(self) -> Option<&'a str> {
        self.provider.map_or_else(
            || self.config.ai_api_key.as_deref(),
            |p| p.api_key.as_deref(),
        )
    }

    /// An opaque reference to the API key in the system credential store.
    pub fn key_reference(self) -> Option<&'a str> {
        self.provider.map_or_else(
            || self.config.ai_key_reference.as_deref(),
            |p| p.key_reference.as_deref(),
        )
    }

    /// Custom request headers for this endpoint.
    pub fn headers(self) -> &'a BTreeMap<String, String> {
        self.provider
            .map_or(&self.config.ai_headers, |p| &p.headers)
    }

    fn saved_thinking(self) -> ThinkingLevel {
        self.provider.map_or_else(
            || self.config.ai_thinking.unwrap_or_default(),
            |p| {
                self.model()
                    .and_then(|m| p.model_efforts.get(m).copied())
                    .unwrap_or_else(|| self.legacy_thinking().unwrap_or_default().legacy())
            },
        )
    }

    fn legacy_thinking(self) -> Option<ThinkingLevel> {
        let provider = self.provider?;
        provider
            .thinking
            .filter(|_| self.model() == provider.model.as_deref())
    }

    /// Resolve the controls and their origin from this service's full model ID.
    pub fn thinking_profile_info(self) -> (ModelThinking, ThinkingSource) {
        let Some(model) = self.model() else {
            return (ModelThinking::default(), ThinkingSource::Unknown);
        };
        let protocol = self.protocol();
        if let Some(p) = self.provider {
            for (profiles, source) in [
                (&p.model_thinking, ThinkingSource::Manual),
                (&p.reported_thinking, ThinkingSource::Provider),
            ] {
                if let Some(profile) = profiles.get(model)
                    && profile.kind.supports(protocol)
                {
                    return (profile.clone(), source);
                }
            }
        }
        if let Some(profile) = ModelThinking::known(protocol, model) {
            return (profile, ThinkingSource::Model);
        }
        if self.legacy_thinking().is_some() || self.saved_thinking() != ThinkingLevel::Default {
            return (ModelThinking::legacy(protocol), ThinkingSource::Legacy);
        }
        (ModelThinking::default(), ThinkingSource::Unknown)
    }

    /// Effective controls used by the model picker and request encoder.
    pub fn thinking_profile(self) -> ModelThinking {
        self.thinking_profile_info().0
    }

    /// The current preference, resolved against the available settings.
    pub fn thinking_level(self) -> ThinkingLevel {
        self.thinking_profile().resolve(self.saved_thinking())
    }

    /// An explicit model-specific request, if the user selected an available option.
    pub fn thinking_request(self) -> Option<ThinkingRequest> {
        self.thinking_profile().request(self.saved_thinking())
    }

    /// An upstream effort string carried forward until a model-specific choice replaces it.
    pub fn imported_effort(self) -> Option<&'a str> {
        let value = match self.provider {
            Some(provider) => {
                let model = self.model()?;
                if provider.model_efforts.contains_key(model) || self.legacy_thinking().is_some() {
                    return None;
                }
                provider.imported_efforts.get(model)?.as_str()
            }
            None if self.config.ai_thinking.is_none() => {
                self.config.ai_reasoning_effort.as_deref()?
            }
            None => return None,
        };
        let value = value.trim();
        (!value.is_empty()).then_some(value)
    }
}

// Only the built-in specifications use this name. Keep wire IDs and provider keys intact.
fn model_spec_id(model: &str) -> std::borrow::Cow<'_, str> {
    let id = model.rsplit('/').next().unwrap_or(model).trim();
    let date = id.len().saturating_sub(11);
    let name = if is_date_suffix(&id.as_bytes()[date..]) {
        &id[..date]
    } else {
        id.rsplit_once('-')
            .filter(|(_, version)| {
                id.get(..7)
                    .is_some_and(|s| s.eq_ignore_ascii_case("claude-"))
                    && version.len() == 8
                    && version.bytes().all(|byte| byte.is_ascii_digit())
            })
            .map_or(id, |(name, _)| name)
    };
    if name.bytes().any(|byte| byte.is_ascii_uppercase()) {
        name.to_ascii_lowercase().into()
    } else {
        name.into()
    }
}

fn is_date_suffix(bytes: &[u8]) -> bool {
    matches!(bytes, [b'-', _, _, _, _, b'-', _, _, b'-', _, _])
        && bytes
            .iter()
            .enumerate()
            .all(|(i, b)| matches!(i, 0 | 5 | 8) || b.is_ascii_digit())
}
