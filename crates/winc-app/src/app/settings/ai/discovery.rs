//! Discover missing context, image input and reasoning settings without importing unrelated models.
use super::*;
use std::time::{Duration, Instant};

const RETRY_AFTER: Duration = Duration::from_secs(300);

#[derive(Debug)]
pub(in crate::app::settings) struct DiscoveryMiss {
    pub(super) provider: String,
    model: String,
    at: Instant,
    missing: Missing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Missing {
    window: bool,
    thinking: bool,
    vision: bool,
}

impl Missing {
    fn for_model(provider: &AiProvider, model: &str) -> Self {
        let compatible = |profile: &ModelThinking| profile.kind.supports(provider.protocol);
        Self {
            vision: !provider.reported_vision.contains_key(model),
            window: !provider.context_windows.contains_key(model)
                && !provider.reported_windows.contains_key(model),
            thinking: !provider.model_thinking.get(model).is_some_and(compatible)
                && !provider
                    .reported_thinking
                    .get(model)
                    .is_some_and(compatible),
        }
    }

    fn any(self) -> bool {
        self.window || self.thinking || self.vision
    }
}

impl App {
    /// A saved provider's expanded model may differ from the project selection.
    /// Draft endpoints are contacted only by an explicit catalog refresh.
    fn discovery_service(&self) -> Option<AiService<'_>> {
        if self.settings.open {
            if self.settings.selected.page() != SettingsPage::Ai || self.settings.ai_draft.is_some()
            {
                return None;
            }
            self.ai_catalog_model()
        } else {
            self.agent_service()
        }
    }

    pub(in crate::app) fn track_model_capabilities(&mut self) {
        if self.link.proxy.is_none() || !self.settings.open && !self.agent_tab_shown() {
            return;
        }
        if let Some((read, endpoint)) = self.pending_model_lookup() {
            self.start_catalog_read(read, endpoint);
        }
    }

    fn pending_model_lookup(&self) -> Option<(CatalogRead, Endpoint)> {
        let service = self.discovery_service()?;
        let provider = service.provider?;
        let model = service.model().filter(|m| !m.trim().is_empty())?;
        let missing = Missing::for_model(provider, model);
        if !missing.any()
            || self
                .settings
                .model_reads
                .values()
                .any(|read| read.target.provider.as_ref() == Some(&provider.name))
            || self
                .settings
                .key_writes
                .values()
                .any(|write| write.target.provider.as_ref() == Some(&provider.name))
            || self.settings.discovery_misses.iter().any(|miss| {
                miss.provider == provider.name
                    && miss.model == model
                    && miss.missing == missing
                    && miss.at.elapsed() < RETRY_AFTER
            })
        {
            return None;
        }
        Some((
            CatalogRead {
                target: ServiceTarget::new(service),
                draft: None,
                lookup_model: Some(model.to_owned()),
            },
            service_endpoint_for(service),
        ))
    }

    pub(super) fn finish_model_lookup(&mut self, read: CatalogRead, models: Vec<ModelInfo>) {
        let (Some(model), Some(service)) = (read.lookup_model, self.discovery_service()) else {
            return;
        };
        if service.model() != Some(&model) || read.target != ServiceTarget::new(service) {
            return;
        }
        let Some(name) = read.target.provider else {
            return;
        };
        let active = self.agent_provider_name() == Some(name.as_str())
            && self.agent_model() == Some(model.as_str());
        let Some(provider) = self.config.ai_providers.iter_mut().find(|p| p.name == name) else {
            return;
        };
        // Recheck both fields separately. A manual edit during the read must win,
        // even if the other field is still missing.
        let before = Missing::for_model(provider, &model);
        let mut vision_changed = false;
        if let Some(info) = models.into_iter().find(|m| m.id == model) {
            if let Some(vision) = info.vision {
                vision_changed =
                    provider.reported_vision.insert(model.clone(), vision) != Some(vision);
            }
            if before.window
                && let Some(limit) = info.context_window.filter(|n| *n > 0)
            {
                provider.reported_windows.insert(model.clone(), limit);
            }
            if before.thinking
                && let Some(profile) = info.thinking.filter(|p| p.kind.supports(provider.protocol))
            {
                provider.reported_thinking.insert(model.clone(), profile);
            }
        }
        let missing = Missing::for_model(provider, &model);
        self.settings.discovery_misses.retain(|miss| {
            miss.at.elapsed() < RETRY_AFTER && (miss.provider != name || miss.model != model)
        });
        if missing.any() {
            self.settings.discovery_misses.push(DiscoveryMiss {
                provider: name,
                model,
                at: Instant::now(),
                missing,
            });
        }
        if before != missing || vision_changed {
            if active {
                self.save_agent_window();
            } else {
                self.save_config();
                self.request_redraw();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use winc_config::{AiProtocol, ContextWindowSource, ThinkingSource};

    const MODEL: &str = "workbuddy/deepseek-v4.1-flash";

    fn app_with_services(url: &str) -> App {
        let mut a = AiProvider::new("First".into(), AiProtocol::ChatCompletions, url.to_owned());
        a.api_key = Some("first-fixture".into());
        a.models = vec![MODEL.to_owned(), "custom".into()];
        a.select_model(Some(MODEL.into()));
        let mut b = a.clone();
        b.name = "Second".into();
        b.api_key = Some("second-fixture".into());
        b.context_windows.insert(MODEL.into(), 8_192);
        App::for_test(
            Default::default(),
            Config {
                ai_providers: vec![a, b],
                ..Config::default()
            },
        )
    }

    #[test]
    fn context_window_discovery_reads_only_the_selected_service_and_keeps_usage() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut app = app_with_services(&format!("http://{}/v1", listener.local_addr().unwrap()));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        app.store.config_path = Some(path.clone());
        app.agent.chat.usage = Some(29_100);
        let (ticket, endpoint) = app.pending_model_lookup().unwrap();
        assert_eq!(endpoint.context_window, Some(1_000_000));
        let reference = ticket.target.reference.clone();
        app.settings.model_reads.insert(1, ticket);
        assert!(app.pending_model_lookup().is_none());
        assert!(!app.ai_settings_loading());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let lines: Vec<_> = BufReader::new(&stream)
                .lines()
                .map(Result::unwrap)
                .take_while(|line| !line.is_empty())
                .collect();
            assert_eq!(lines[0], "GET /v1/models HTTP/1.1");
            assert!(
                lines
                    .iter()
                    .any(|line| line.eq_ignore_ascii_case("Authorization: Bearer first-fixture"))
            );
            let body = r#"{"data":[{"id":"unused","context_window":65536},
              {"id":"deepseek-v4.1-flash","context_length":8192},
              {"id":"custom","context_window":32768,"supportedReasoningEfforts":["low"]},
              {"id":"workbuddy/deepseek-v4.1-flash","capabilities":{"contextWindow":"128000","supported_reasoning_efforts":["none","HIGH"]}}]}"#;
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        });
        let catalog = read_catalog(endpoint, reference.as_deref()).unwrap();
        server.join().unwrap();
        app.ai_models_fetched(1, Ok(catalog));
        assert_eq!(app.agent_context().limit, 128_000);
        assert_eq!(
            app.agent_context().source,
            Some(ContextWindowSource::Provider)
        );
        assert_eq!(app.agent_context().tokens, 29_100);
        assert!(app.pending_model_lookup().is_none());
        assert_eq!(app.agent_models(), [MODEL, "custom"]);
        let (saved, problems) = Config::load_from(&path);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(saved.ai_providers[0].reported_windows.len(), 1);
        assert_eq!(saved.ai_service_context_window(), Some(128_000));
        assert_eq!(saved.ai_providers[0].reported_thinking.len(), 1);
        let (profile, source) = saved.ai_default_service().thinking_profile_info();
        assert_eq!(source, ThinkingSource::Provider);
        assert_eq!(
            profile.levels().collect::<Vec<_>>(),
            [
                ThinkingLevel::Default,
                ThinkingLevel::Off,
                ThinkingLevel::High
            ]
        );
        assert_eq!(
            saved
                .ai_named_service("Second")
                .unwrap()
                .thinking_profile_info()
                .1,
            ThinkingSource::Model
        );
        assert!(saved.ai_providers[1].reported_thinking.is_empty());
        assert!(saved.ai_providers[1].reported_windows.is_empty());
        assert_eq!(
            saved.ai_named_service("Second").unwrap().context_window(),
            Some(8192)
        );
        app.agent_local_command("/context 65536");
        assert_eq!(app.agent_context().limit, 65_536);
        assert_eq!(app.agent_context().tokens, 29_100);
        app.agent_local_command("/context auto");
        assert_eq!(app.agent_context().limit, 128_000);
        assert_eq!(app.agent_context().tokens, 29_100);
    }

    #[test]
    fn context_window_discovery_discards_late_results_and_backs_off_after_a_miss() {
        let mut app = app_with_services("https://fixture.example/v1");
        let reply = || {
            vec![ModelInfo {
                vision: None,
                id: MODEL.into(),
                context_window: Some(16_384),
                thinking: None,
            }]
        };
        let pending = app.pending_model_lookup().unwrap().0;
        app.select_project_ai_provider(2);
        app.finish_model_lookup(pending, reply());
        assert_eq!(app.agent_context().limit, 8192);
        // A manually configured window still needs thinking discovery.
        assert!(app.pending_model_lookup().is_some());
        app.select_project_ai_provider(1);
        let pending = app.pending_model_lookup().unwrap().0;
        app.set_agent_model("custom".into());
        app.finish_model_lookup(pending, reply());
        assert_eq!(app.agent_context().source, None);
        app.set_agent_model(MODEL.into());
        let pending = app.pending_model_lookup().unwrap().0;
        app.config.ai_providers[0].api_key = Some("rotated-fixture".into());
        app.finish_model_lookup(pending, reply());
        let pending = app.pending_model_lookup().unwrap().0;
        app.agent_local_command("/context 65536");
        app.finish_model_lookup(pending, reply());
        assert_eq!(
            app.agent_context().source,
            Some(ContextWindowSource::Manual)
        );
        assert!(app.pending_model_lookup().is_none());
        app.agent_local_command("/context auto");
        let pending = app.pending_model_lookup().unwrap().0;
        app.settings.model_reads.insert(2, pending);
        app.ai_models_fetched(2, Err("HTTP 404".into()));
        assert_eq!(app.agent_context().source, Some(ContextWindowSource::Model));
        assert!(app.pending_model_lookup().is_none());
        app.settings.discovery_misses[0].at -= RETRY_AFTER;
        assert!(app.pending_model_lookup().is_some());
        assert!(
            app.config
                .ai_providers
                .iter()
                .all(|p| p.reported_windows.is_empty())
        );
    }
    #[test]
    fn manual_window_does_not_prevent_thinking_discovery_and_pending_edits_win() {
        let mut app = app_with_services("https://fixture.example/v1");
        app.select_project_ai_provider(2);
        let pending = app.pending_model_lookup().unwrap().0;
        let reply = || {
            vec![ModelInfo {
                vision: None,
                id: MODEL.into(),
                context_window: Some(64_000),
                thinking: Some(ModelThinking::default()),
            }]
        };
        app.finish_model_lookup(pending, reply());
        let service = app.agent_service().unwrap();
        assert_eq!(service.thinking_profile_info().1, ThinkingSource::Provider);
        assert_eq!(service.thinking_profile().levels().count(), 1);
        assert_eq!(service.context_window(), Some(8192));
        assert!(app.pending_model_lookup().is_none());
        app.select_project_ai_provider(1);
        let pending = app.pending_model_lookup().unwrap().0;
        app.config.ai_providers[0]
            .model_thinking
            .insert(MODEL.into(), ModelThinking::default());
        app.finish_model_lookup(pending, reply());
        assert!(app.config.ai_providers[0].reported_thinking.is_empty());
        let service = app.agent_service().unwrap();
        assert_eq!(service.thinking_profile_info().1, ThinkingSource::Manual);
        assert_eq!(service.context_window(), Some(64_000));
    }
}
