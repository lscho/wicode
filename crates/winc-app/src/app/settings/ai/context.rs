//! Query the selected provider in the background without importing its entire catalog.
use super::*;
use std::time::{Duration, Instant};

const RETRY_AFTER: Duration = Duration::from_secs(300);

#[derive(Debug)]
pub(in crate::app::settings) struct ContextMiss {
    pub(super) provider: String,
    model: String,
    at: Instant,
}

impl App {
    /// Most frames only look up two keys. Do not unlock credentials on the UI thread.
    pub(in crate::app) fn track_context_window(&mut self) {
        if self.link.proxy.is_none() || self.settings.open || !self.agent_tab_shown() {
            return;
        }
        if let Some((read, endpoint)) = self.pending_context_read() {
            self.start_catalog_read(read, endpoint);
        }
    }

    fn pending_context_read(&self) -> Option<(CatalogRead, Endpoint)> {
        let service = self.agent_service()?;
        let provider = service.provider?;
        let model = service.model().filter(|m| !m.trim().is_empty())?;
        if provider.context_windows.contains_key(model)
            || provider.reported_windows.contains_key(model)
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
            || self.settings.context_misses.iter().any(|miss| {
                miss.provider == provider.name
                    && miss.model == model
                    && miss.at.elapsed() < RETRY_AFTER
            })
        {
            return None;
        }
        Some((
            CatalogRead {
                target: ServiceTarget::new(service),
                draft: None,
                context_model: Some(model.to_owned()),
            },
            service_endpoint_for(service),
        ))
    }

    pub(super) fn finish_context_read(&mut self, read: CatalogRead, models: Vec<ModelInfo>) {
        let (Some(model), Some(service)) = (read.context_model, self.agent_service()) else {
            return;
        };
        let Some(provider) = service.provider else {
            return;
        };
        // Selection, credentials or a manual override may have changed during the request.
        if service.model() != Some(&model)
            || read.target != ServiceTarget::new(service)
            || provider.context_windows.contains_key(&model)
            || provider.reported_windows.contains_key(&model)
        {
            return;
        }
        let Some(tokens) = models
            .iter()
            .find(|m| m.id == model)
            .and_then(|m| m.context_window)
            .filter(|n| *n > 0)
        else {
            let provider = provider.name.clone();
            self.settings
                .context_misses
                .retain(|miss| miss.at.elapsed() < RETRY_AFTER);
            self.settings.context_misses.push(ContextMiss {
                provider,
                model,
                at: Instant::now(),
            });
            return;
        };
        let Some(provider) = self.agent_provider_mut() else {
            return;
        };
        provider.reported_windows.insert(model, tokens);
        self.save_agent_window();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use winc_config::{AiProtocol, ContextWindowSource};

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
        let (ticket, endpoint) = app.pending_context_read().unwrap();
        assert_eq!(endpoint.context_window, Some(1_000_000));
        let reference = ticket.target.reference.clone();
        app.settings.model_reads.insert(1, ticket);
        assert!(app.pending_context_read().is_none());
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
              {"id":"custom","context_window":32768},
              {"id":"workbuddy/deepseek-v4.1-flash","capabilities":{"contextWindow":"128000"}}]}"#;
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
        assert!(app.pending_context_read().is_none());
        assert_eq!(app.agent_models(), [MODEL, "custom"]);
        let (saved, problems) = Config::load_from(&path);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(saved.ai_providers[0].reported_windows.len(), 1);
        assert_eq!(saved.ai_service_context_window(), Some(128_000));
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
                id: MODEL.into(),
                context_window: Some(16_384),
                thinking: None,
            }]
        };
        let pending = app.pending_context_read().unwrap().0;
        app.select_project_ai_provider(2);
        app.finish_context_read(pending, reply());
        assert_eq!(app.agent_context().limit, 8192);
        assert!(app.pending_context_read().is_none());
        app.select_project_ai_provider(1);
        let pending = app.pending_context_read().unwrap().0;
        app.set_agent_model("custom".into());
        app.finish_context_read(pending, reply());
        assert_eq!(app.agent_context().source, None);
        app.set_agent_model(MODEL.into());
        let pending = app.pending_context_read().unwrap().0;
        app.config.ai_providers[0].api_key = Some("rotated-fixture".into());
        app.finish_context_read(pending, reply());
        let pending = app.pending_context_read().unwrap().0;
        app.agent_local_command("/context 65536");
        app.finish_context_read(pending, reply());
        assert_eq!(
            app.agent_context().source,
            Some(ContextWindowSource::Manual)
        );
        assert!(app.pending_context_read().is_none());
        app.agent_local_command("/context auto");
        let pending = app.pending_context_read().unwrap().0;
        app.settings.model_reads.insert(2, pending);
        app.ai_models_fetched(2, Err("HTTP 404".into()));
        assert_eq!(app.agent_context().source, Some(ContextWindowSource::Model));
        assert!(app.pending_context_read().is_none());
        app.settings.context_misses[0].at -= RETRY_AFTER;
        assert!(app.pending_context_read().is_some());
        assert!(
            app.config
                .ai_providers
                .iter()
                .all(|p| p.reported_windows.is_empty())
        );
    }
}
