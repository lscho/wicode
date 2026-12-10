//! A resource subscription waits for the next change on the same MCP session.

use super::*;
use std::cell::Cell;

pub(super) const UPDATED: &str = "notifications/resources/updated";

pub(super) struct Change {
    uri: String,
    updated: Cell<bool>,
}

impl Change {
    pub(super) fn observe(&self, message: &Json) {
        if let Some(uri) = message
            .get("params")
            .and_then(|p| p.get("uri"))
            .and_then(Json::as_str)
            && (uri == self.uri
                || uri
                    .strip_prefix(&self.uri)
                    .is_some_and(|suffix| self.uri.ends_with('/') || suffix.starts_with('/')))
        {
            self.updated.set(true);
        }
    }
}

impl Client {
    pub(in crate::app::agent::mcp) fn wait_for_resource(
        &mut self,
        uri: &str,
        cancel: &Cancel,
        progress: &dyn Fn(&'static str),
    ) -> Result<(), Error> {
        self.subscribe_resource(uri, cancel, progress, false, &mut |_| Ok(false))
    }

    pub(in crate::app::agent::mcp) fn subscribe_resource(
        &mut self,
        uri: &str,
        cancel: &Cancel,
        progress: &dyn Fn(&'static str),
        read_initial: bool,
        snapshot: &mut impl FnMut(&mut Client) -> Result<bool, Error>,
    ) -> Result<(), Error> {
        if !self.supports_subscriptions {
            return Err(Error::Rpc(
                -32601,
                t!("agent-mcp-watch-unsupported").to_owned(),
            ));
        }
        let mut cursor = http::EventCursor::default();
        let mut response = match &self.wire {
            Wire::Http(http) => {
                Some(http.resource_events(self.version, &cursor, self.deadline, cancel)?)
            }
            Wire::Stdio(_) => None,
        };
        self.resource_watch = Some(Change {
            uri: uri.to_owned(),
            updated: Cell::new(false),
        });
        let params = || Json::object([("uri", text(uri))]);
        let subscription = self.request("resources/subscribe", params(), cancel, &|_| {});
        let needs_unsubscribe = !matches!(
            &subscription,
            Err(Error::Rpc(..) | Error::Http(400..=499, _))
        );
        let result = subscription.and_then(|_| {
            progress(t!("agent-mcp-watch-waiting"));
            if read_initial && !snapshot(self)? {
                return Ok(());
            }
            loop {
                self.wait_for_update(&mut response, &mut cursor, cancel, progress)?;
                if !snapshot(self)? {
                    return Ok(());
                }
            }
        });
        self.resource_watch = None;
        // The session owns this subscription even when the acknowledgement was lost.
        if needs_unsubscribe {
            let deadline = std::mem::replace(&mut self.deadline, SHUTDOWN);
            let _ = self.request(
                "resources/unsubscribe",
                params(),
                &Cancel::default(),
                &|_| {},
            );
            self.deadline = deadline;
        }
        result
    }

    fn wait_for_update(
        &self,
        response: &mut Option<http::Response>,
        cursor: &mut http::EventCursor,
        cancel: &Cancel,
        progress: &dyn Fn(&'static str),
    ) -> Result<(), Error> {
        let watch = self.resource_watch.as_ref().ok_or(Error::Invalid)?;
        while !watch.updated.replace(false) {
            let until = Instant::now() + self.deadline;
            let message = match &self.wire {
                Wire::Stdio(stdio) => stdio.receive(cancel, until),
                Wire::Http(http) => {
                    if response.is_none() {
                        wait_to_reconnect(cursor.retry, cancel)?;
                        match http.resource_events(self.version, cursor, self.deadline, cancel) {
                            Ok(next) => {
                                progress(t!("agent-mcp-watch-waiting"));
                                *response = Some(next);
                            }
                            Err(
                                Error::Disconnected | Error::TimedOut | Error::Http(500..=599, _),
                            ) => continue,
                            Err(error) => return Err(error),
                        }
                    }
                    response.as_ref().ok_or(Error::Invalid)?.next_message(
                        cancel,
                        Instant::now() + self.deadline,
                        Some(cursor),
                    )
                }
            };
            match message {
                Ok(message) => self.on_watch_message(&message, watch, cancel)?,
                Err(Error::TimedOut) => {}
                Err(Error::Disconnected) if matches!(&self.wire, Wire::Http(_)) => {
                    progress(t!("agent-mcp-watch-reconnecting"));
                    *response = None;
                }
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    fn on_watch_message(
        &self,
        message: &Json,
        watch: &Change,
        cancel: &Cancel,
    ) -> Result<(), Error> {
        if message.get("jsonrpc").and_then(Json::as_str) != Some("2.0") {
            return Err(Error::Invalid);
        }
        if let Some(method) = message.get("method").and_then(Json::as_str) {
            if let Some(id) = message.get("id") {
                if id.as_number().is_none() && !id.as_str().is_some_and(|id| id.len() <= 1024) {
                    return Err(Error::Invalid);
                }
                let reply = if method == "ping" {
                    ("result", Json::Object(Default::default()))
                } else {
                    rpc_error(-32601, "Unsupported client method")
                };
                self.send(&rpc([("id", id.clone()), reply]), cancel, self.deadline)?;
            } else if method == UPDATED {
                watch.observe(message);
            }
        }
        Ok(())
    }
}

impl Http {
    fn resource_events(
        &self,
        protocol: Option<&str>,
        cursor: &http::EventCursor,
        timeout: Duration,
        cancel: &Cancel,
    ) -> Result<http::Response, Error> {
        let mut headers = self.headers(protocol);
        headers.push(("Accept".into(), "text/event-stream".into()));
        if let Some(id) = &cursor.id {
            headers.push(("Last-Event-ID".into(), id.clone()));
        }
        let response = http::request_with("GET", &self.uri, &headers, None, timeout, cancel, true)?;
        match response.headers.status {
            404 if self.session.get().is_some() => return Err(Error::SessionExpired),
            405 => {
                return Err(Error::Rpc(
                    -32601,
                    t!("agent-mcp-watch-http-unsupported").to_owned(),
                ));
            }
            _ => response.headers.check()?,
        }
        if !response.headers.is_event_stream() {
            return Err(Error::Invalid);
        }
        Ok(response)
    }
}

pub(in crate::app::agent::mcp) fn wait_to_reconnect(
    retry: Duration,
    cancel: &Cancel,
) -> Result<(), Error> {
    let start = Instant::now();
    let retry = retry.max(Duration::from_millis(100));
    while let Some(remaining) = retry.checked_sub(start.elapsed()) {
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        std::thread::sleep(remaining.min(Duration::from_millis(100)));
    }
    Ok(())
}
