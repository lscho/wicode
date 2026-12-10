//! A running subscription keeps its session and publishes distinct snapshots.
use super::*;

pub(super) struct Subscription<'a> {
    pub server: &'a Registration,
    pub root: &'a Path,
    pub shell: &'a Shell,
    pub cancel: &'a Cancel,
    pub emit: &'a dyn Fn(AgentEvent),
    pub ask: &'a dyn Fn(ApprovalRequest) -> Decision,
    pub store: Option<&'a checkpoint::Store>,
}

impl Subscription<'_> {
    pub(super) fn run(&self, uri: &str, activity: &str) -> Result<Saved, transport::Error> {
        let mut latest = None;
        let mut account: Option<Option<String>> = None;
        let mut failures = 0;
        let progress = |status: &'static str| {
            (self.emit)(AgentEvent::Log(activity.to_owned(), status.to_owned()));
        };
        loop {
            if self.cancel.is_cancelled() {
                return Err(transport::Error::Cancelled);
            }
            if let Some(account) = &account {
                auth::check_binding(self.server, account.as_deref())?;
            }
            let started = std::time::Instant::now();
            let result = auth::connect(self.server, self.root, self.shell, self.cancel).and_then(
                |mut wire| {
                    if account.get_or_insert_with(|| wire.binding.clone()) != &wire.binding {
                        return Err(transport::Error::ToolChanged);
                    }
                    let binding = wire.binding.as_deref();
                    let mut snapshot = |client: &mut client::Client| {
                        auth::check_binding(self.server, binding)?;
                        let mut interaction =
                            elicitation::Exchange::new(&self.server.name, self.ask, self.emit)
                                .bound(self.server, binding);
                        let mut source =
                            read(client, uri, self.cancel, &mut interaction, self.store)?;
                        let media = std::mem::take(&mut source.media);
                        let data = (source.encode(), media);
                        if latest.as_ref() != Some(&data) {
                            failures = 0;
                            self.publish(uri, &data);
                            latest = Some(data);
                        }
                        Ok(true)
                    };
                    wire.client
                        .subscribe_resource(uri, self.cancel, &progress, true, &mut snapshot)
                },
            );
            if started.elapsed() >= Duration::from_secs(15) {
                failures = 0;
            }
            match result {
                Ok(()) => return Ok(Saved::default()),
                Err(
                    transport::Error::Disconnected
                    | transport::Error::TimedOut
                    | transport::Error::SessionExpired
                    | transport::Error::Http(500..=599, _),
                ) if failures < 4 => {
                    failures += 1;
                    progress(t!("agent-mcp-watch-reconnecting"));
                    client::watch::wait_to_reconnect(
                        Duration::from_millis(250 << failures),
                        self.cancel,
                    )?;
                }
                Err(error) => return Err(error),
            }
        }
    }

    fn publish(&self, uri: &str, (output, media): &(String, media::Media)) {
        let id = format!("{ACTIVITY_PREFIX}{}", sessions::new_id());
        (self.emit)(AgentEvent::Started(ai::ToolCall {
            id: id.clone(),
            name: READ.into(),
            arguments: Json::object([("tool", text(&self.server.name)), ("uri", text(uri))])
                .compact(),
        }));
        media.clone().emit(&id, self.emit);
        (self.emit)(AgentEvent::Result {
            id,
            status: ToolStatus::Done,
            output: output.clone(),
            wire: ChatMessage::new("assistant", ""),
        });
    }
}
