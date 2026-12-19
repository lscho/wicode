//! 设置里联网相关项的测试：代理的方式和地址，调用模型时附加的请求头。

use std::collections::BTreeMap;

use super::*;
use crate::app::input::context_menu::{MenuCommand, MenuTarget};
use crate::app::settings::ProxyMode;

#[test]
fn the_proxy_is_chosen_from_a_menu_or_typed() {
    let mut app = blank_app(false);
    app.open_settings();
    app.settings_show_page(SettingsPage::General);
    paint(&mut app);
    app.settings_open_menu(Setting::Proxy);
    assert_eq!(
        app.overlays.context_menu.as_ref().map(|m| &m.target),
        Some(&MenuTarget::Proxy)
    );
    assert!(app.menu_checked(MenuCommand::ProxyMode(ProxyMode::DEFAULT)));

    // 地址无效时留在输入框中说明原因；有效的地址写入配置，显示时不带用户名和密码。
    app.run_menu_command(MenuCommand::ProxyMode(ProxyMode::Custom));
    app.edit_field(|f| f.insert("proxy.example"));
    app.settings_commit_field();
    assert!(app.settings.error.is_some());
    app.edit_field(|f| {
        f.select_all();
        f.insert("http://u:p@127.0.0.1:9/")
    });
    paint(&mut app);
    app.settings_commit_field();
    assert_eq!(
        app.config.network_proxy.as_deref(),
        Some("http://u:p@127.0.0.1:9/")
    );
    assert_eq!(app.proxy_mode(), ProxyMode::Custom);
    assert_eq!(app.proxy_text(), "http://127.0.0.1:9");
    assert!(app.settings.changed.contains(&Setting::Proxy));

    // 换成「环境变量」时去掉地址；默认的方式不写入配置。
    app.settings_open_menu(Setting::Proxy);
    app.run_menu_command(MenuCommand::ProxyMode(ProxyMode::Environment));
    assert_eq!(app.config.network_proxy, None);
    let written = (ProxyMode::DEFAULT != ProxyMode::Environment).then_some(false);
    assert_eq!(app.config.system_proxy, written);
    assert_eq!(app.proxy_mode(), ProxyMode::Environment);
    app.settings_reset(Setting::Proxy);
    assert_eq!(
        (app.config.network_proxy, app.config.system_proxy),
        (None, None)
    );
}

#[test]
fn request_headers_are_added_replaced_and_removed() {
    let mut app = blank_app(false);
    app.open_settings();
    app.settings_show_page(SettingsPage::Ai);
    app.settings_open_menu(Setting::AiProviderAdd);
    app.edit_field(|f| f.insert("Test provider"));
    app.settings_commit_field();
    app.settings_open_menu(Setting::AiProviderCreate);
    paint(&mut app);

    // 「添加请求头…」输入时换成输入框，名称不合规时留在输入框中。
    app.settings_open_menu(Setting::AddAiHeader);
    paint(&mut app);
    let row = *app.settings_layout().row(Setting::AddAiHeader).unwrap();
    assert!(row.control.w < row.row.w);
    app.edit_field(|f| f.insert("bad name: v"));
    app.settings_commit_field();
    assert!(app.settings.error.is_some());
    app.edit_field(|f| {
        f.select_all();
        f.insert("x-opencode-session: winc")
    });
    app.settings_commit_field();
    let added = BTreeMap::from([("x-opencode-session".to_owned(), "winc".to_owned())]);
    assert_eq!(app.ai_settings_service().headers(), &added);
    assert_eq!(
        app.settings.selected,
        Setting::AiHeader("x-opencode-session")
    );

    // 名称只差大小写时代替原来的一项；清空值即移除，选中回到「添加请求头…」。
    app.settings_open_menu(Setting::AddAiHeader);
    app.edit_field(|f| f.insert("X-OpenCode-Session: s2"));
    app.settings_commit_field();
    let replaced = BTreeMap::from([("X-OpenCode-Session".to_owned(), "s2".to_owned())]);
    assert_eq!(app.ai_settings_service().headers(), &replaced);
    paint(&mut app);
    app.settings_open_menu(app.settings.selected);
    app.edit_field(|f| {
        f.set_text("");
        true
    });
    app.settings_commit_field();
    assert!(app.ai_settings_service().headers().is_empty());
    assert_eq!(app.settings.selected, Setting::AddAiHeader);
}

#[test]
fn the_api_key_is_masked_in_settings_and_bound_to_the_provider_url() {
    let mut app = blank_app(false);
    let temp = tempfile::tempdir().unwrap();
    let config = temp.path().join("settings.json");
    app.store.config_path = Some(config.clone());
    app.open_settings();
    app.settings_show_page(SettingsPage::Ai);
    app.settings_open_menu(Setting::AiProviderAdd);
    app.edit_field(|f| f.insert("Fixture"));
    app.settings_commit_field();
    app.settings_open_menu(Setting::AiProviderCreate);
    app.settings_start_editing(Setting::AiApiKey);
    assert!(matches!(&app.settings.editing, Some((_, field)) if field.is_masked()));
    let fixture = "in-memory-test-provider-key";
    app.edit_field(|f| f.insert(fixture));
    app.settings_commit_field();
    assert!(app.ai_settings_service().key().is_none());
    let text = std::fs::read_to_string(&config).unwrap();
    assert!(text.contains("apiKeyRef") && !text.contains(fixture));
    let (reloaded, issues) = Config::parse(&text);
    assert!(issues.is_empty());
    let service = reloaded.ai_named_service("Fixture").unwrap();
    let reference = service.key_reference().unwrap();
    let mut endpoint = winc_editor::ai::service_endpoint_for(service);
    crate::credentials::unlock_ai_key(&mut endpoint, Some(reference)).unwrap();
    assert_eq!(endpoint.api_key.as_deref(), Some(fixture));
    endpoint.base_url = "https://other.example.invalid/v1".into();
    assert!(crate::credentials::unlock_ai_key(&mut endpoint, Some(reference)).is_err());
    app.settings_start_editing(Setting::AiApiKey);
    app.settings_commit_field();
    assert_eq!(app.ai_settings_service().key_reference(), Some(reference));
    assert!(app.settings.editing.is_none());
}

#[test]
fn a_provider_draft_owns_its_catalog_and_model_edits() {
    use winc_config::{AiProtocol, AiProvider, ThinkingLevel};
    use winc_i18n::t;

    const FLASH: &str = "workbuddy/deepseek-v4.1-flash";

    fn activate(app: &mut App, setting: Setting) {
        app.settings.selected = setting;
        app.settings_scroll_into_view();
        paint(app);
        let layout = app.settings_layout();
        let control = layout.row(setting).unwrap().control.intersect(layout.body);
        assert!(control.w > 0.0 && control.h > 0.0, "{setting:?}");
        click(
            app,
            (control.x + control.w / 2.0, control.y + control.h / 2.0),
        );
    }

    fn fill(app: &mut App, setting: Setting, value: &str) {
        activate(app, setting);
        assert_eq!(
            app.settings.editing.as_ref().map(|(s, _)| *s),
            Some(setting)
        );
        app.edit_field(|field| {
            field.select_all();
            field.insert(value)
        });
        app.settings_commit_field();
        assert!(app.settings.error.is_none());
    }

    let fixture = tempfile::tempdir().unwrap();
    let config = fixture.path().join("config.json");
    let mut app = blank_app(false);
    app.store.config_path = Some(config.clone());
    let mut first = AiProvider::new(
        "First".into(),
        AiProtocol::Responses,
        "https://first.example/v1".into(),
    );
    first.models = vec!["stable".into()];
    first.select_model(Some("stable".into()));
    app.config.ai_providers = vec![first];
    app.open_settings();
    app.settings_show_page(SettingsPage::Ai);
    let overview = app.settings_layout();
    assert!(overview.row(Setting::AiProviderItem("First")).is_some());
    assert!(overview.row(Setting::AiFetchModels).is_none());
    shoot_if_asked(&mut app, "ai-provider-overview");

    activate(&mut app, Setting::AiProviderAdd);
    fill(&mut app, Setting::AiProviderName, "Gateway");
    fill(&mut app, Setting::AiBaseUrl, "https://gateway.example/v1");
    fill(&mut app, Setting::AiModelAdd, "small");
    assert_eq!(
        app.ai_thinking_profile_value(),
        t!("settings-ai-thinking-profile-unavailable")
    );
    activate(&mut app, Setting::AiThinking);
    app.run_menu_command(MenuCommand::AiThinking(ThinkingLevel::Default));
    assert_eq!(app.ai_settings_levels(), [ThinkingLevel::Default]);
    fill(&mut app, Setting::AiModelAdd, FLASH);
    assert_eq!(app.ai_catalog_model_value(Setting::AiThinkingProfile), None);
    assert_eq!(
        app.ai_thinking_profile_value(),
        t!("settings-ai-thinking-profile-detected", count = 4)
    );
    assert_eq!(
        app.choice_text(Setting::AiThinking).0,
        t!("settings-ai-thinking-service-default")
    );
    assert_eq!(
        app.ai_settings_levels(),
        [
            ThinkingLevel::Default,
            ThinkingLevel::Off,
            ThinkingLevel::Low,
            ThinkingLevel::High,
            ThinkingLevel::Max,
        ]
    );
    activate(&mut app, Setting::AiThinkingProfile);
    assert_eq!(app.settings.editing.as_ref().unwrap().1.text(), "");
    app.settings_cancel_field();
    assert!(app.ai_model_context_summary().unwrap().contains("1M"));
    activate(&mut app, Setting::AiModelContext);
    assert_eq!(app.settings.editing.as_ref().unwrap().1.text(), "");
    app.settings_cancel_field();
    for setting in [Setting::AiThinkingProfile, Setting::AiModelContext] {
        assert!(
            app.ai_model_details(setting)
                .unwrap()
                .contains(t!("agent-context-spec"))
        );
    }
    assert!(
        app.ai_model_details(Setting::AiThinkingProfile)
            .unwrap()
            .contains(crate::layout::thinking_label(ThinkingLevel::Max))
    );
    shoot_if_asked(&mut app, "ai-thinking-auto");
    fill(&mut app, Setting::AiModelContext, "131072");
    fill(
        &mut app,
        Setting::AiThinkingProfile,
        "effort: off,low,xhigh",
    );
    activate(&mut app, Setting::AiThinking);
    app.run_menu_command(MenuCommand::AiThinking(ThinkingLevel::XHigh));
    let layout = app.settings_layout();
    let parent = layout.row(Setting::AiModelItem(1)).unwrap().row;
    let details = layout.row(Setting::AiModelContext).unwrap().row;
    assert!(details.x > parent.x && details.y >= parent.bottom());
    assert_eq!(app.ai_catalog_model().unwrap().model(), Some(FLASH));
    assert_eq!(app.ai_settings_service().model(), Some("small"));
    assert_eq!(app.agent_model(), Some("stable"));
    assert_eq!(app.config.ai_providers.len(), 1);
    for setting in [Setting::AiThinkingProfile, Setting::AiModelContext] {
        assert!(
            app.ai_model_details(setting)
                .unwrap()
                .contains(t!("agent-context-manual"))
        );
    }
    shoot_if_asked(&mut app, "ai-provider-model-details");

    activate(&mut app, Setting::AiProviderCreate);
    let (saved, problems) = Config::load_from(&config);
    assert!(problems.is_empty(), "{problems:?}");
    let saved = saved.ai_named_service("Gateway").unwrap();
    assert_eq!(saved.base_url(), Some("https://gateway.example/v1"));
    assert_eq!(saved.models(), ["small", FLASH]);
    assert_eq!(saved.model(), Some("small"));
    assert_eq!(saved.thinking_level(), ThinkingLevel::Default);
    let flash = saved.for_model(FLASH).unwrap();
    assert_eq!(flash.context_window(), Some(131072));
    assert_eq!(flash.thinking_level(), ThinkingLevel::XHigh);
    assert_eq!(
        flash.thinking_profile().levels().collect::<Vec<_>>(),
        [
            ThinkingLevel::Default,
            ThinkingLevel::Off,
            ThinkingLevel::Low,
            ThinkingLevel::XHigh
        ]
    );

    activate(&mut app, Setting::AiModelItem(1));
    activate(&mut app, Setting::AiModelDelete);
    assert_eq!(app.ai_settings_service().models(), ["small"]);
    assert_eq!(app.agent_models(), ["stable"]);
    activate(&mut app, Setting::AiProviderBack);
    activate(&mut app, Setting::AiProviderAdd);
    fill(&mut app, Setting::AiProviderName, "Discarded");
    fill(&mut app, Setting::AiModelAdd, "draft-model");
    activate(&mut app, Setting::AiProviderBack);
    assert!(app.config.ai_named_service("Discarded").is_none());
    assert!(
        app.settings_layout()
            .row(Setting::AiProviderItem("Gateway"))
            .is_some()
    );
    shoot_if_asked(&mut app, "ai-provider-overview");
}

#[test]
fn standalone_settings_bind_the_opening_project_and_sync_its_model_capabilities() {
    use crate::winc::{SettingsTarget, Winc};
    use winc_config::{AiProtocol, AiProvider, ThinkingSource};

    const MODEL: &str = "workbuddy/deepseek-v4.1-flash";
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("config.json");
    let mut editor = app_with(tmp.path(), false);
    let project = editor.session_path().unwrap().to_owned();
    let other = tmp.path().join("other.wicode-project");
    let mut default = AiProvider::new(
        "Default".into(),
        AiProtocol::ChatCompletions,
        "https://default.example/v1".into(),
    );
    default.select_model(Some(MODEL.to_owned()));
    let mut team = default.clone();
    team.name = "Team".into();
    team.base_url = "https://team.example/v1".into();
    team.reported_windows.insert(MODEL.into(), 128_000);
    team.reported_vision.insert(MODEL.into(), true);
    team.reported_thinking
        .insert(MODEL.into(), Default::default());
    editor.config.ai_provider = Some("Default".into());
    editor.config.ai_providers = vec![default, team];
    let mut settings = blank_app(false);
    settings.window.settings_only = true;
    settings.config = editor.config.clone();
    settings.store.config_path = Some(path.clone());
    let mut windows = Winc::new(None, None);
    let main = windows.add_detached(editor);
    let dialog = windows.add_detached(settings);
    let app = windows.app(dialog);
    assert!(app.session_path().is_none());
    app.set_ai_settings_project(Some(project.clone()));
    app.open_settings_local(SettingsTarget::Page(SettingsPage::Ai));
    app.select_project_ai_provider(2);
    assert!(app.menu_checked(MenuCommand::AiProjectProvider(2)));
    app.open_settings_local(SettingsTarget::Setting(Setting::AiFetchModels));
    assert_eq!(app.ai_settings_service().provider.unwrap().name, "Team");
    assert_eq!(
        app.agent_service().unwrap().thinking_profile_info().1,
        ThinkingSource::Provider
    );
    windows.settle_for_test();
    let editor = windows.app(main);
    assert_eq!(editor.agent_provider_name(), Some("Team"));
    assert_eq!(editor.agent_context().limit, 128_000);
    assert_eq!(editor.agent_service().unwrap().accepts_images(), Some(true));
    assert_eq!(
        editor.agent_service().unwrap().thinking_profile_info().1,
        ThinkingSource::Provider
    );

    let app = windows.app(dialog);
    app.set_ai_settings_project(Some(other.clone()));
    app.open_settings_local(SettingsTarget::Setting(Setting::AiProjectProvider));
    assert!(app.menu_checked(MenuCommand::AiProjectProvider(0)));
    assert_eq!(app.agent_provider_name(), Some("Default"));
    assert_eq!(
        app.agent_service().unwrap().thinking_profile_info().1,
        ThinkingSource::Model
    );
    app.select_project_ai_provider(1);
    let (saved, problems) = Config::load_from(&path);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(saved.ai_provider.as_deref(), Some("Default"));
    assert_eq!(
        saved.ai_named_service("Team").unwrap().accepts_images(),
        Some(true)
    );
    assert_eq!(saved.ai_default_service().accepts_images(), None);
    assert_eq!(saved.ai_project_provider(Some(&project)), Some("Team"));
    assert_eq!(saved.ai_project_provider(Some(&other)), Some("Default"));
}
