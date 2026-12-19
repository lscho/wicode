//! Accessibility for the settings dialog and its existing controls.
use super::*;
use crate::layout::{Setting, SettingControl, SettingsLayout, SettingsPage};

#[derive(Clone)]
pub(crate) enum Control {
    Page(SettingsPage),
    Row(Setting, Option<AiScope>),
    Search,
    Close,
    Scroll,
    NavScroll,
    Choice(MenuTarget, isize, String),
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) struct AiScope {
    provider: Option<&'static str>,
    draft: Option<u64>,
    model: Option<String>,
}

impl App {
    pub(crate) fn capture_accessible_settings(&mut self, layout: &SettingsLayout) {
        let Some(mut frame) = self.window.accessibility.frame.take() else {
            return;
        };
        frame.root_only();
        let dialog = node_id(ROOT, "settings");
        let mut node = frame.node(Role::Dialog, layout.card, t!("settings-title"));
        node.set_modal();
        frame.add(ROOT, dialog, node, None);
        frame.focused_node = dialog;

        let search = node_id(dialog, "search");
        let mut input = frame.node(
            Role::SearchInput,
            layout.search,
            t!("settings-search-placeholder"),
        );
        input.set_value(self.settings.search.text());
        input.add_action(Action::Focus);
        input.add_action(Action::SetValue);
        frame.add(
            dialog,
            search,
            input,
            Some(Target::Settings(Control::Search)),
        );
        if self.focus == Focus::SettingsSearch {
            frame.focused_node = search;
        }
        let navigation = node_id(dialog, "pages");
        let mut pages = frame.node(Role::TabList, layout.nav_body, t!("settings-title"));
        pages.add_action(Action::ScrollUp);
        pages.add_action(Action::ScrollDown);
        frame.add(
            dialog,
            navigation,
            pages,
            Some(Target::Settings(Control::NavScroll)),
        );
        for &(page, area) in &layout.pages {
            let area = area.intersect(layout.nav_body);
            if area.h <= 1.0 {
                continue;
            }
            let page_id = node_id(dialog, ("page", page.title()));
            let mut tab = frame.node(Role::Tab, area, page.title());
            tab.set_selected(!layout.searching && page == layout.page);
            tab.add_action(Action::Click);
            frame.add(
                navigation,
                page_id,
                tab,
                Some(Target::Settings(Control::Page(page))),
            );
        }

        let close = node_id(dialog, "close");
        let mut button = frame.node(Role::Button, layout.close, t!("common-close"));
        button.add_action(Action::Click);
        frame.add(
            dialog,
            close,
            button,
            Some(Target::Settings(Control::Close)),
        );

        let body = node_id(dialog, "body");
        let mut list = frame.node(Role::ScrollView, layout.body, layout.page.title());
        list.add_action(Action::ScrollUp);
        list.add_action(Action::ScrollDown);
        frame.add(dialog, body, list, Some(Target::Settings(Control::Scroll)));
        for row in &layout.rows {
            let area = row.row.intersect(layout.body);
            if area.h <= 1.0 {
                continue;
            }
            let setting = row.setting;
            let scope = self.accessible_ai_scope(setting);
            let key = node_id(body, (format!("{setting:?}"), &scope));
            let role = if setting == Setting::AiApiKey {
                Role::PasswordInput
            } else if setting.is_text_field() {
                Role::TextInput
            } else {
                match setting.control() {
                    SettingControl::Switch => Role::CheckBox,
                    SettingControl::Choice => Role::ComboBox,
                    SettingControl::Stepper => Role::SpinButton,
                    SettingControl::Link => Role::Link,
                    SettingControl::Preview => Role::Label,
                    _ => Role::Button,
                }
            };
            let label = self.settings.listed.setting_label(setting);
            let mut node = frame.node(role, area, label);
            if !self
                .settings
                .editing
                .as_ref()
                .is_some_and(|(current, _)| *current == setting)
                && let Some(details) = self.ai_model_details(setting)
            {
                node.set_description(details);
            } else if let Some(description) = setting.description() {
                node.set_description(description.into_owned());
            }
            if let Setting::AiModelItem(index) = setting {
                node.set_expanded(self.settings.listed.ai_model == Some(index));
                if let Some(status) = self.ai_model_status(label) {
                    node.set_description(status);
                }
            }
            if role != Role::Label {
                node.add_action(Action::Click);
                node.add_action(Action::Focus);
            }
            if setting.is_text_field() {
                let editing = self
                    .settings
                    .editing
                    .as_ref()
                    .filter(|(current, _)| *current == setting);
                if setting != Setting::AiApiKey {
                    if let Some((_, field)) = editing {
                        node.set_value(field.text());
                    } else if let Some(value) = self.accessible_setting_value(setting) {
                        node.set_value(value);
                    }
                }
                node.add_action(Action::SetValue);
                if let Some((_, error)) =
                    self.settings.error.as_ref().filter(|(s, _)| *s == setting)
                {
                    node.set_description(error.as_str());
                }
            }
            match setting.control() {
                SettingControl::Switch => node.set_toggled(if self.switch_on(setting) {
                    accesskit::Toggled::True
                } else {
                    accesskit::Toggled::False
                }),
                SettingControl::Choice => node.set_value(self.choice_text(setting).0),
                SettingControl::Stepper => {
                    node.add_action(Action::Increment);
                    node.add_action(Action::Decrement);
                }
                _ => {}
            }
            frame.add(
                body,
                key,
                node,
                Some(Target::Settings(Control::Row(setting, scope))),
            );
            if self.settings.selected == setting
                && matches!(self.focus, Focus::Settings | Focus::Setting)
            {
                frame.focused_node = key;
            }
        }
        self.window.accessibility.frame = Some(frame);
    }

    fn accessible_ai_scope(&self, setting: Setting) -> Option<AiScope> {
        if setting.page() != SettingsPage::Ai {
            return None;
        }
        let listed = &self.settings.listed;
        let model = match setting {
            Setting::AiModelItem(index) => Some(index),
            setting if setting.is_ai_model_detail() => listed.ai_model,
            _ => None,
        };
        Some(AiScope {
            provider: listed.ai_provider,
            draft: self.ai_settings_draft_id(),
            model: model.and_then(|index| listed.ai_models.get(index).cloned()),
        })
    }

    fn accessible_setting_value(&self, setting: Setting) -> Option<String> {
        let service = self.ai_settings_service();
        match setting {
            Setting::AiBaseUrl => service.base_url().map(str::to_owned),
            Setting::AiModel => service.model().map(str::to_owned),
            Setting::AiReasoningEffort => self.config.ai_reasoning_effort.clone(),
            Setting::AiProviderName => service.provider.map(|p| p.name.clone()),
            Setting::AiThinkingProfile => Some(self.ai_thinking_profile_value()),
            Setting::AiModelContext => self.ai_model_context_summary(),
            Setting::AiWebSearch => self.config.ai_web_search.clone(),
            _ => None,
        }
    }

    pub(super) fn accessible_setting_action(&mut self, target: Control, request: ActionRequest) {
        if !self.settings.open {
            return;
        }
        if let Control::Choice(owner, tag, title) = target {
            if request.action == Action::Click
                && self.overlays.context_menu.as_ref().is_some_and(|m| m.target == owner)
                && self.popup().is_some_and(|popup| popup.levels[0].rows.iter().any(|row| {
                    matches!(row, PopupRow::Item { tag: key, label, enabled: true, .. } if *key == tag && label.title == title)
                }))
            {
                self.choose_popup(tag);
            }
            return;
        }
        if self.popup().is_some() {
            return;
        }
        match (target, request.action) {
            (Control::Page(page), Action::Click) => self.settings_show_page(page),
            (Control::Close, Action::Click) => self.close_settings(),
            (Control::Search, Action::Focus) => self.focus_settings_search(),
            (Control::Search, Action::SetValue) => {
                if let Some(ActionData::Value(value)) = request.data {
                    self.focus_settings_search();
                    self.settings.search.set_text(&value);
                    self.settings_search_changed();
                }
            }
            (
                control @ (Control::Scroll | Control::NavScroll),
                Action::ScrollUp | Action::ScrollDown,
            ) => {
                let sign = if request.action == Action::ScrollUp {
                    -1.0
                } else {
                    1.0
                };
                if matches!(control, Control::NavScroll) {
                    let page = self.settings_layout().nav_body.h;
                    self.settings_nav_scroll_by(sign * page);
                } else {
                    let page = self.settings_scroll_area().0.h;
                    self.settings_scroll_by(sign * page);
                }
            }
            (Control::Row(setting, scope), action)
                if self.settings_layout().row(setting).is_some()
                    && self.accessible_ai_scope(setting) == scope =>
            {
                self.settings_leave_field();
                self.settings.selected = setting;
                self.set_focus(Focus::Settings);
                self.settings.keyboard = true;
                match action {
                    Action::Focus => self.settings_scroll_into_view(),
                    Action::Click => self.settings_activate(),
                    Action::Increment | Action::Decrement => {
                        self.settings_step(action == Action::Increment)
                    }
                    Action::SetValue if setting.is_text_field() => {
                        if let Some(ActionData::Value(value)) = request.data {
                            self.settings_start_editing(setting);
                            if let Some((_, field)) = &mut self.settings.editing {
                                field.set_text(&value);
                            }
                            self.settings_commit_field();
                        }
                    }
                    _ => {}
                }
                self.request_redraw();
            }
            _ => {}
        }
    }
}
