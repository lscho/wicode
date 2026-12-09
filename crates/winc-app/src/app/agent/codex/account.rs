//! Account operations run on the runtime connection without creating a model turn.
use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

const RPC_TIMEOUT: Duration = Duration::from_secs(30);
const LOGIN_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Clone, Copy)]
pub(in crate::app::agent) enum Mode {
    Status,
    Login,
}

pub(super) fn run(
    rpc: &mut Connection,
    mode: Mode,
    local: bool,
    cancel: &Cancel,
    emit: &dyn Fn(AgentEvent),
    ask: &dyn Fn(ApprovalRequest) -> Decision,
) -> Result<(), String> {
    if matches!(mode, Mode::Login) && !local {
        return Err(t!("agent-account-login-ssh").to_owned());
    }
    let Some(_) = reply(rpc, 1, cancel)? else {
        return Ok(());
    };
    rpc.send(Json::object([("method", s("initialized"))]))?;
    let call = ai::ToolCall {
        id: sessions::new_id(),
        name: if matches!(mode, Mode::Login) {
            "codex_login"
        } else {
            "codex_account"
        }
        .into(),
        arguments: "null".into(),
    };
    let id = call.id.clone();
    emit(AgentEvent::Started(call));
    let result = match mode {
        Mode::Status => status(rpc, cancel).map(|s| s.map(|s| (ToolStatus::Done, s))),
        Mode::Login => login(rpc, &id, cancel, ask),
    };
    let (status, text) = match &result {
        Ok(Some((status, text))) => (*status, text.as_str()),
        Ok(None) => (ToolStatus::Interrupted, ""),
        Err(text) => (ToolStatus::Failed, text.as_str()),
    };
    emit(AgentEvent::Result {
        id,
        status,
        wire: ChatMessage::new("assistant", ""),
        output: if status == ToolStatus::Failed {
            text.to_owned()
        } else {
            String::new()
        },
    });
    if let Ok(Some((_, text))) = result {
        emit(AgentEvent::Answer(ChatMessage::new("assistant", text)));
        Ok(())
    } else {
        result.map(|_| ())
    }
}

fn reply(rpc: &Connection, id: u32, cancel: &Cancel) -> Result<Option<Json>, String> {
    let deadline = Instant::now() + RPC_TIMEOUT;
    while !cancel.is_cancelled() {
        if Instant::now() >= deadline {
            return Err(t!("agent-account-timeout").to_owned());
        }
        if let Some(event) = rpc
            .poll()
            .map_err(|_| t!("agent-account-closed").to_owned())?
            && event.get("id").and_then(Json::as_number) == Some(id.into())
            && event.get("method").is_none()
        {
            return event
                .get("result")
                .cloned()
                .map(Some)
                .ok_or_else(|| t!("agent-account-unavailable").to_owned());
        }
    }
    Ok(None)
}

fn status(rpc: &mut Connection, cancel: &Cancel) -> Result<Option<String>, String> {
    rpc.request(
        2,
        "account/read",
        Json::object([("refreshToken", Json::Bool(false))]),
    )?;
    let Some(info) = reply(rpc, 2, cancel)? else {
        return Ok(None);
    };
    let account = info.get("account").unwrap_or(&Json::Null);
    let text = match get(account, "type") {
        "chatgpt" => {
            let plan = get(account, "planType");
            let plan = if plan.is_empty()
                || !plan
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            {
                String::new()
            } else {
                format!(" · **{plan}**")
            };
            let mut text = format!("**ChatGPT**{plan}");
            rpc.request(3, "account/rateLimits/read", Json::Null)?;
            let limits = match reply(rpc, 3, cancel) {
                Ok(Some(data)) => quota_windows(&data),
                Ok(None) => return Ok(None),
                Err(_) => String::new(),
            };
            text.push_str("\n\n");
            text.push_str(if limits.is_empty() {
                t!("agent-account-no-limits")
            } else {
                &limits
            });
            text
        }
        "apiKey" => t!("agent-account-api-key").to_owned(),
        "amazonBedrock" => t!("agent-account-bedrock").to_owned(),
        "" if account == &Json::Null
            && info.get("requiresOpenaiAuth").and_then(Json::as_bool) == Some(false) =>
        {
            t!("agent-account-provider-auth").to_owned()
        }
        "" if account == &Json::Null => t!("agent-account-sign-in-needed").to_owned(),
        _ => t!("agent-account-runtime-auth").to_owned(),
    };
    Ok(Some(text))
}

fn quota_windows(data: &Json) -> String {
    use std::fmt::Write;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let single = data.get("rateLimits").into_iter();
    let buckets = data.get("rateLimitsByLimitId").and_then(Json::as_object);
    let buckets: Vec<_> = buckets
        .filter(|v| !v.is_empty())
        .map_or_else(|| single.collect(), |v| v.values().collect());
    let mut text = String::new();
    for quota in buckets {
        let cap = |value: &str| {
            value
                .chars()
                .filter(|c| !c.is_control())
                .take(80)
                .collect::<String>()
        };
        let label = [get(quota, "limitName"), get(quota, "limitId")]
            .into_iter()
            .find(|name| !name.is_empty())
            .map_or_else(|| "Codex".into(), cap);
        let mut windows = Vec::new();
        for name in ["primary", "secondary"] {
            let Some(window) = quota.get(name) else {
                continue;
            };
            let Some(percent) = window
                .get("usedPercent")
                .and_then(Json::as_number)
                .filter(|n| n.is_finite() && *n >= 0.0)
            else {
                continue;
            };
            let minutes = window
                .get("windowDurationMins")
                .and_then(Json::as_number)
                .filter(|n| n.is_finite() && *n > 0.0);
            let used = (percent.clamp(0.0, 1000.0) * 10.0).round() / 10.0;
            let mut line = match minutes {
                Some(m) if (m % 1440.0) == 0.0 => {
                    t!("agent-account-limit-days", count = m / 1440.0, used = used)
                }
                Some(m) if (m % 60.0) == 0.0 => {
                    t!("agent-account-limit-hours", count = m / 60.0, used = used)
                }
                Some(m) => t!("agent-account-limit-minutes", count = m, used = used),
                None => t!("agent-account-limit-use", used = used),
            };
            if let Some(reset) = window
                .get("resetsAt")
                .and_then(Json::as_number)
                .filter(|n| n.is_finite() && *n >= 0.0)
            {
                let remaining = (reset as u64).saturating_sub(now).div_ceil(60);
                let _ = write!(
                    line,
                    " · {}",
                    t!("agent-account-limit-reset", minutes = remaining)
                );
            }
            windows.push(line);
        }
        if !windows.is_empty() {
            let _ = writeln!(text, "**{}**\n", review::plain(&label));
            for line in windows {
                let _ = writeln!(text, "- {line}");
            }
            text.push('\n');
        }
    }
    text.trim().to_owned()
}

fn login_url(url: &str) -> bool {
    !url.chars().any(|c| c.is_whitespace() || c.is_control())
        && url
            .strip_prefix("https://")
            .and_then(|s| s.split_once('/'))
            .is_some_and(|(host, _)| matches!(host, "auth.openai.com" | "chatgpt.com"))
}

fn login(
    rpc: &mut Connection,
    call_id: &str,
    cancel: &Cancel,
    ask: &dyn Fn(ApprovalRequest) -> Decision,
) -> Result<Option<(ToolStatus, String)>, String> {
    rpc.request(
        4,
        "account/login/start",
        Json::object([("type", s("chatgpt"))]),
    )?;
    let Some(started) = reply(rpc, 4, cancel)? else {
        return Ok(None);
    };
    let id = get(&started, "loginId");
    let url = get(&started, "authUrl");
    if id.is_empty() || get(&started, "type") != "chatgpt" || !login_url(url) {
        return Err(t!("agent-account-login-invalid").to_owned());
    }
    let deadline = Instant::now() + LOGIN_TIMEOUT;
    let choice = ask(ApprovalRequest {
        call_id: call_id.to_owned(),
        tool: "codex_login".into(),
        title: t!("agent-account-login").to_owned(),
        detail: url.to_owned(),
        choices: vec![],
        diff: vec![],
        edit: None,
        elicitation: None,
    });
    if matches!(choice, Decision::Allow) {
        while !cancel.is_cancelled() && Instant::now() < deadline {
            if let Some(event) = rpc
                .poll()
                .map_err(|_| t!("agent-account-closed").to_owned())?
                && get(&event, "method") == "account/login/completed"
                && let Some(params) = event.get("params").filter(|p| get(p, "loginId") == id)
            {
                return if params.get("success").and_then(Json::as_bool) == Some(true) {
                    Ok(Some((
                        ToolStatus::Done,
                        t!("agent-account-signed-in").to_owned(),
                    )))
                } else {
                    Err(t!("agent-account-login-failed").to_owned())
                };
            }
        }
    }
    rpc.request(
        5,
        "account/login/cancel",
        Json::object([("loginId", s(id))]),
    )?;
    if cancel.is_cancelled() {
        return Ok(None);
    }
    if matches!(choice, Decision::Allow) {
        Err(t!("agent-account-timeout").to_owned())
    } else {
        let _ = reply(rpc, 5, cancel)?;
        Ok(Some((
            ToolStatus::Denied,
            t!("agent-account-login-cancelled").to_owned(),
        )))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::process::Command;

    fn drive(
        script: &str,
        mode: Mode,
        answer: impl Fn(ApprovalRequest) -> Decision,
    ) -> Vec<AgentEvent> {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script]);
        let root = tempfile::tempdir().unwrap();
        let turn = Turn {
            session: Default::default(),
            root: root.path().to_owned(),
            prompt: String::new(),
            images: Vec::new(),
            scope: permissions::Scope::default(),
            action: Some(Action::Account(mode)),
            tracking: None,
            goal_commands: None,
            native_review: None,
        };
        let (_, steer) = mpsc::channel();
        let events = Mutex::new(Vec::new());
        turn.drive(
            &mut command,
            &Cancel::default(),
            steer,
            &|event| {
                events.lock().unwrap().push(event);
            },
            &answer,
            None,
        )
        .unwrap();
        events.into_inner().unwrap()
    }

    #[test]
    fn account_reads_quota_buckets_without_a_thread_or_personal_data() {
        let events = drive(
            r#"
            set -eu
            read -r init
            case "$init" in *'"method":"initialize"'*) ;; *) exit 2;; esac
            echo '{"id":1,"result":{}}'
            read -r ready
            read -r account
            case "$account" in *account/read*refreshToken*false*) ;; *) exit 3;; esac
            echo '{"id":2,"result":{"account":{"type":"chatgpt","planType":"pro","email":"private@example.invalid"},"requiresOpenaiAuth":true}}'
            read -r rate
            case "$rate" in *account/rateLimits/read*) ;; *) exit 4;; esac
            echo '{"id":3,"result":{"rateLimits":{"primary":{"usedPercent":99}},"rateLimitsByLimitId":{"codex":{"limitName":"Standard","primary":{"usedPercent":25,"windowDurationMins":300},"secondary":{"usedPercent":40,"windowDurationMins":10080}},"other":{"limitName":"Additional","primary":{"usedPercent":12,"windowDurationMins":15}}}}}'
        "#,
            Mode::Status,
            |_| panic!("status asked for approval"),
        );
        let output = events
            .iter()
            .find_map(|event| match event {
                AgentEvent::Answer(message) => Some(message.content.as_str()),
                _ => None,
            })
            .unwrap();
        for part in ["pro", "Standard", "Additional", "25", "40", "12"] {
            assert!(output.contains(part), "{output}");
        }
        assert!(!output.contains("99") && !output.contains("private@example"));
        assert!(events.iter().all(|e| !matches!(e, AgentEvent::Thread(_))));
    }

    #[test]
    fn a_running_turn_keeps_an_account_command_in_the_draft() {
        let mut app = App::for_test(Default::default(), Default::default());
        app.agent.chat.codex = Some(Default::default());
        app.agent.chat.begin();
        let (sender, receiver) = mpsc::channel();
        app.agent.chat.steering = Some(sender);
        app.agent.chat.input.set_text("/account login");
        app.start_agent_request("/account login".into(), false);
        assert_eq!(app.agent.chat.input.text(), "/account login");
        assert!(matches!(
            receiver.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));
        assert!(app.agent.chat.pending.is_empty());
        app.start_agent_request("请继续检查文档".into(), false);
        assert_eq!(receiver.try_recv().unwrap(), "请继续检查文档");
    }

    #[test]
    fn login_waits_for_the_matching_browser_callback_and_cancels_a_declined_request() {
        let handshake = r#"
            set -eu
            read -r init
            echo '{"id":1,"result":{}}'
            read -r ready
            read -r login
            case "$login" in *account/login/start*chatgpt*) ;; *) exit 2;; esac
            echo '{"id":4,"result":{"type":"chatgpt","loginId":"pending","authUrl":"https://auth.openai.com/oauth/authorize?state=fixture"}}'
        "#;
        let success = format!(
            "{handshake}\n{}",
            r#"
            echo '{"method":"account/login/completed","params":{"loginId":"another","success":false}}'
            echo '{"method":"account/login/completed","params":{"loginId":"pending","success":true}}'
        "#
        );
        let events = drive(&success, Mode::Login, |request| {
            assert_eq!(request.tool, "codex_login");
            assert!(request.detail.contains("state=fixture"));
            Decision::Allow
        });
        assert!(events.iter().any(|e| matches!(e, AgentEvent::Answer(answer) if answer.content == t!("agent-account-signed-in"))));
        assert!(!format!("{events:?}").contains("state=fixture"));
        let cancel = format!(
            "{handshake}\n{}",
            r#"
            read -r cancel
            case "$cancel" in *account/login/cancel*pending*) ;; *) exit 3;; esac
            echo '{"id":5,"result":{"status":"canceled"}}'
        "#
        );
        let events = drive(&cancel, Mode::Login, |_| Decision::Deny);
        assert!(events.iter().any(|e| matches!(
            e,
            AgentEvent::Result {
                status: ToolStatus::Denied,
                ..
            }
        )));
        assert!(!login_url("https://auth.openai.com.attacker.invalid/path"));
        assert!(!login_url(
            "https://auth.openai.com@redirection.invalid/path"
        ));
    }
}
