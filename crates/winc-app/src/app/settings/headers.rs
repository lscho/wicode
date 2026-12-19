//! 「AI」页的请求头：每个请求头一行，右侧填写值；末尾的「添加请求头…」按「名称: 值」添加。

use super::*;
use crate::layout::kept;

impl App {
    /// Update field visibility and request header rows for the provider being edited.
    pub(in crate::app) fn refresh_ai_settings_rows(&mut self) {
        if self
            .settings
            .ai_provider
            .as_deref()
            .is_some_and(|name| self.config.ai_named_service(name).is_none())
        {
            self.settings.ai_provider = None;
            self.settings.ai_model = None;
            if self.settings.selected.page() == SettingsPage::Ai {
                self.settings_cancel_field();
                self.settings.selected = Setting::AiProjectProvider;
                self.settings.scroll = 0.0;
            }
        }
        let draft = self.settings.ai_draft.is_some();
        let provider = if draft {
            Some(t!("settings-ai-provider-new"))
        } else {
            self.settings.ai_provider.as_deref().map(kept)
        };
        let service = self.ai_settings_service();
        let models = provider.map_or_else(Vec::new, |_| service.models());
        let mut roles = Vec::new();
        if !models.is_empty()
            && let Some(provider) = service.provider
        {
            let builtins = crate::app::agent::delegation::BUILTIN_ROLES;
            roles.extend(builtins);
            roles.extend(
                provider
                    .agent_roles
                    .keys()
                    .map(|s| kept(s))
                    .filter(|s| !builtins.contains(s)),
            );
        }
        let model = self
            .settings
            .ai_model
            .as_ref()
            .and_then(|chosen| models.iter().position(|id| id == chosen));
        let legacy = self.config.ai_providers.is_empty() && !draft && self.has_legacy_ai_service();
        let names = service.headers().keys().map(|name| kept(name)).collect();
        if model.is_none() && self.settings.ai_model.take().is_some() {
            if self
                .settings
                .editing
                .as_ref()
                .is_some_and(|(setting, _)| setting.is_ai_model_detail())
            {
                self.settings_cancel_field();
            }
            if self.settings.selected.is_ai_model_detail() {
                self.settings.selected = Setting::AiModelAdd;
            }
        }
        self.settings.listed.ai_providers = self
            .config
            .ai_providers
            .iter()
            .map(|p| kept(&p.name))
            .collect();
        self.settings.listed.ai_provider = provider;
        self.settings.listed.ai_draft = draft;
        self.settings.listed.ai_models = models;
        self.settings.listed.ai_roles = roles;
        self.settings.listed.ai_model = model;
        self.settings.listed.ai_legacy = legacy;
        self.settings.listed.ai_headers = names;
    }

    /// 开始编辑时输入框中的内容：请求头的值；「添加请求头…」为空。
    pub(super) fn ai_header_value(&self, setting: Setting) -> Option<String> {
        match setting {
            Setting::AiHeader(name) => self.ai_settings_service().headers().get(name).cloned(),
            _ => None,
        }
    }

    /// 提交请求头一行的值 `value`，清空即移除这一项；「添加请求头…」在第一个冒号处分开名称和
    /// 值，与已有的一项只差大小写时代替该项。
    ///
    /// 无法发送时留在输入框中并说明原因，配置不变。
    pub(super) fn settings_commit_ai_header(&mut self, setting: Setting, value: Option<String>) {
        let (name, value) = match (setting, value) {
            (Setting::AiHeader(name), value) => (name.to_owned(), value),
            (_, None) => return self.settings_cancel_field(),
            (_, Some(line)) => match line.split_once(':') {
                Some((name, value)) => (name.trim().to_owned(), Some(value.trim().to_owned())),
                None => (line, Some(String::new())),
            },
        };
        if let Some(value) = &value
            && !Config::ai_header_valid(&name, value)
        {
            let message = t!("settings-ai-header-invalid").to_owned();
            self.settings.error = Some((setting, message));
            self.request_redraw();
            return;
        }
        self.settings_cancel_field();

        let index = (self.settings.listed.ai_headers.iter()).position(|&n| n == name);
        let mut headers = self.ai_settings_service().headers().clone();
        headers.retain(|n, _| !n.eq_ignore_ascii_case(&name));
        let removed = value.is_none();
        if let Some(value) = value {
            headers.insert(name.clone(), value);
        }
        if &headers != self.ai_settings_service().headers() {
            if let Some(provider) = self.ai_settings_provider_mut() {
                provider.headers = headers;
                provider.clear_reported_capabilities();
            } else {
                self.config.ai_headers = headers;
            }
            self.save_ai_editor();
        }
        // 移除后选中原位置上的下一行，没有了就选中「添加请求头…」。
        let listed = &self.settings.listed.ai_headers;
        self.settings.selected = if removed {
            (index.and_then(|index| listed.get(index).or(listed.last())))
                .map_or(Setting::AddAiHeader, |&next| Setting::AiHeader(next))
        } else {
            Setting::AiHeader(kept(&name))
        };
        self.settings_scroll_into_view();
        self.request_redraw();
    }
}
