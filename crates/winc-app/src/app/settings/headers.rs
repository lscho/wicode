//! 「AI」页的请求头：每个请求头一行，右侧填写值；末尾的「添加请求头…」按「名称: 值」添加。

use std::sync::{Mutex, PoisonError};

use super::*;

/// 列出过的请求头名称。设置项只保存 `&'static str`，同一名称只保留一份，数量以用户填写过的
/// 名称为限。
static NAMES: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

impl App {
    /// Update field visibility and request header rows for the provider being edited.
    pub(in crate::app) fn refresh_ai_settings_rows(&mut self) {
        let service = self.ai_settings_service();
        let provider = service.provider.is_some();
        let model = service.model().is_some();
        let legacy = !provider && self.has_legacy_ai_service();
        let names = service.headers().keys().map(|name| kept(name)).collect();
        self.settings.listed.ai_provider = provider;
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
            } else {
                self.config.ai_headers = headers;
            }
            self.save_config();
            self.refresh_ai_settings_rows();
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

/// 返回与 `name` 相同、在程序运行期间一直有效的名称。
fn kept(name: &str) -> &'static str {
    let mut names = NAMES.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(&known) = names.iter().find(|&&known| known == name) {
        return known;
    }
    let known: &'static str = name.to_owned().leak();
    names.push(known);
    known
}
