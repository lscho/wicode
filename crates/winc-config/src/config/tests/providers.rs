use super::*;

#[test]
fn providers_and_thinking_round_trip() {
    let text = r#"{"ai":{
        "provider":"B",
        "providers":[
            {"name":"A","protocol":"messages","baseUrl":"https://a.example/v1","apiKey":"ka",
             "models":["m1","m2"],"model":"m1","thinking":"high",
             "agentRoles":{"审查":"m2"},"contextWindows":{"m2":16000},
             "importedEfforts":{"m2":"provider-specific"}},
            {"name":"B","protocol":"chatCompletions","baseUrl":"https://b.example/v1","models":["x"]}
        ]}}"#;
    let (config, problems) = Config::parse(text);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(config.ai_provider.as_deref(), Some("B"));
    assert_eq!(config.ai_providers.len(), 2);
    let a = &config.ai_providers[0];
    assert_eq!(a.name, "A");
    assert_eq!(a.protocol, AiProtocol::Messages);
    assert_eq!(a.models, ["m1", "m2"]);
    assert_eq!(a.thinking, Some(ThinkingLevel::High));
    let service = config.ai_named_service("A").unwrap();
    let role = service.for_model(&a.agent_roles["审查"]).unwrap();
    assert_eq!(role.context_window(), Some(16000));
    assert_eq!(role.thinking_request(), None);
    assert_eq!(role.imported_effort(), Some("provider-specific"));
    assert_eq!(service.model(), Some("m1"));
    assert!(service.for_model("x").is_none());

    let written = config.to_json();
    let (again, problems) = Config::parse(&written);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(again.ai_providers, config.ai_providers);
    assert_eq!(again.ai_provider, config.ai_provider);
    let mut again = again;
    again.ai_providers[0].select_model(Some("m2".to_owned()));
    assert_eq!(
        again.ai_named_service("A").unwrap().imported_effort(),
        Some("provider-specific")
    );
    again.ai_providers[0].select_thinking(ThinkingLevel::Default);
    assert_eq!(again.ai_named_service("A").unwrap().imported_effort(), None);
}

#[test]
fn project_channel_saves_merge_and_keep_manual_model_capabilities() {
    let dir = std::env::temp_dir().join(format!("winc-config-ai-{}", std::process::id()));
    let path = dir.join("config.json");
    let _ = std::fs::remove_dir_all(&dir);
    let (base, problems) = Config::parse(
        r#"{
        "ai": {
            "provider":"One",
            "providers":[
                {"name":"One","model":"gpt-5.4","thinking":"off"},
                {"name":"Two","protocol":"messages","model":"internal",
                 "modelThinking":{"internal":"budget: off,high=12288"},
                 "modelEfforts":{"internal":"high"}}
            ]
        }
    }"#,
    );
    assert!(problems.is_empty(), "{problems:?}");
    base.save_to(&path, &Config::default()).unwrap();
    let a = dir.join("a");
    let b = dir.join("b");
    let mut first = base.clone();
    first
        .ai_project_providers
        .insert(a.to_str().unwrap().to_owned(), "One".into());
    first.save_to(&path, &base).unwrap();
    let mut second = base.clone();
    second
        .ai_project_providers
        .insert(b.to_str().unwrap().to_owned(), "Two".into());
    let saved = second.save_to(&path, &base).unwrap().config;
    assert_eq!(
        saved
            .ai_project_service(Some(&a))
            .unwrap()
            .thinking_request(),
        None
    );
    assert_eq!(
        saved
            .ai_project_service(Some(&b))
            .unwrap()
            .thinking_request(),
        Some(ThinkingRequest::Budget(Some(12288))),
    );
    assert_eq!(saved.ai_project_providers.len(), 2);
    let mut edited = saved.clone();
    edited.ai_providers.remove(1);
    assert!(edited.ai_project_service(Some(&b)).is_none());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn reasoning_origin_is_local_to_the_qualified_model_and_protocol() {
    use crate::{ModelThinking, ThinkingKind, ThinkingSource as Source};
    const ID: &str = "workbuddy/deepseek-v4.1-flash";
    let mut provider = AiProvider::new(
        "A".into(),
        AiProtocol::ChatCompletions,
        "https://fixture.example".into(),
    );
    provider.models = vec![ID.into(), "unknown".into()];
    provider.select_model(Some(ID.into()));
    provider
        .reported_thinking
        .insert("deepseek-v4.1-flash".into(), ModelThinking::default());
    let mut config = Config {
        ai_providers: vec![provider],
        ..Config::default()
    };
    let source = |config: &Config| config.ai_default_service().thinking_profile_info().1;
    assert_eq!(source(&config), Source::Model);
    config.ai_providers[0]
        .reported_thinking
        .insert(ID.into(), ModelThinking::manual_budget(true));
    assert_eq!(source(&config), Source::Model);
    config.ai_providers[0].reported_thinking.insert(
        ID.into(),
        ModelThinking::named(ThinkingKind::Effort, [ThinkingLevel::Low]),
    );
    assert_eq!(source(&config), Source::Provider);
    config.ai_providers[0]
        .model_thinking
        .insert(ID.into(), ModelThinking::default());
    assert_eq!(source(&config), Source::Manual);
    assert_eq!(
        config
            .ai_default_service()
            .thinking_profile()
            .levels()
            .count(),
        1
    );
    config.ai_providers[0].model_thinking.remove(ID);
    assert_eq!(source(&config), Source::Provider);
    config.ai_providers[0].select_model(Some("unknown".into()));
    assert_eq!(source(&config), Source::Unknown);
    config.ai_providers[0].select_thinking(ThinkingLevel::High);
    assert_eq!(source(&config), Source::Legacy);
}

#[test]
fn planning_modes_round_trip_and_reject_out_of_range_limits() {
    let (config, problems) = Config::parse(
        r#"{"ai":{"planning":"always","delegation":"eager","maxParallelAgents":8,"autoReviewChanges":false,"agentRetries":0}}"#,
    );
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(config.ai_agent.parallel(), 8);
    assert_eq!(config.ai_agent.retries(), 0);
    assert_eq!(config.ai_agent.review_changes, Some(false));
    let (saved, problems) = Config::parse(&config.to_json());
    assert!(problems.is_empty());
    assert_eq!(config.ai_agent, saved.ai_agent);
    let (invalid, errors) = Config::parse(
        r#"{"ai":{"planning":"unknown","delegation":"y","maxParallelAgents":0,"agentRetries":4}}"#,
    );
    assert_eq!(errors.len(), 4);
    assert_eq!(invalid.ai_agent, Default::default());
    assert_eq!(invalid.ai_agent.parallel(), 4);
    assert_eq!(invalid.ai_agent.retries(), 1);
}
