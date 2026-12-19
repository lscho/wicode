use super::*;

struct Project {
    _data: tempfile::TempDir,
    state: PathBuf,
    root: PathBuf,
}

impl Project {
    fn new() -> Self {
        let data = tempfile::tempdir().unwrap();
        let root = data.path().join("project");
        fs::create_dir(&root).unwrap();
        Self {
            state: data.path().join("user/state.json"),
            root: root.canonicalize().unwrap(),
            _data: data,
        }
    }

    fn open(&self, id: Option<&str>) -> Result<Journal, String> {
        Journal::open(Some(&self.state), &self.root, &self.root, id)
    }
}

fn begin(journal: &Journal) -> Turn {
    journal
        .prepare(
            "Record the marker",
            "Record the marker",
            "Original instructions",
            &tool_defs(),
            false,
            None,
            hooks::Plan::default(),
            None,
        )
        .unwrap()
}

fn command(journal: &Journal) -> (ai::ToolCall, ApprovalRequest) {
    let call = ai::ToolCall {
        id: "append".into(),
        name: "run_command".into(),
        arguments: r#"{"command":"printf 'once\\n' >> marker"}"#.into(),
    };
    journal.update(AgentEvent::Answer(ChatMessage::assistant_calls(
        "",
        vec![call.clone()],
    )));
    journal.update(AgentEvent::Started(call.clone()));
    let request = approval_request(&call, None).unwrap();
    (call, request)
}

#[test]
fn cli_sessions_restore_context_and_exclude_concurrent_or_other_workspaces() {
    let project = Project::new();
    let first = project.open(None).unwrap();
    begin(&first);
    let id = first.id().to_owned();
    assert!(
        matches!(project.open(Some(&id)), Err(error) if error == t!("agent-cli-session-busy", id = id.as_str()))
    );
    assert_eq!(
        list(Some(&project.state), &project.root, &project.root).unwrap(),
        [(id.clone(), "Record the marker".into())]
    );
    assert!(
        Journal::open(
            Some(&project.state),
            &project.root,
            &project.root.join("replacement"),
            Some(&id)
        )
        .is_err()
    );
    assert!(project.open(Some("../outside")).is_err());
    first.update(AgentEvent::FinalAnswer(ChatMessage::new(
        "assistant",
        "Marker recorded",
    )));
    first.update(AgentEvent::Done);
    drop(first);

    let next = project.open(Some(&id)).unwrap();
    let turn = next
        .prepare(
            "Explain the marker",
            "Explain the marker",
            "Current instructions",
            &tool_defs(),
            false,
            None,
            hooks::Plan::default(),
            None,
        )
        .unwrap();
    let content: Vec<_> = turn
        .history
        .iter()
        .map(|message| message.content.as_str())
        .collect();
    assert_eq!(
        content,
        [
            "Current instructions",
            "Record the marker",
            "Marker recorded",
            "Explain the marker"
        ]
    );
    assert_eq!(next.id(), id);
}

#[test]
fn cli_retries_include_the_original_result_and_reuse_approved_effects() {
    let project = Project::new();
    let first = project.open(None).unwrap();
    begin(&first);
    let id = first.id().to_owned();
    let (call, approval) = command(&first);
    assert!(matches!(first.authorize(&approval, false), Decision::Allow));
    first.update(AgentEvent::Result {
        id: call.id.clone(),
        status: ToolStatus::Done,
        wire: ChatMessage::tool_result(&call.id, "exit 0"),
        output: "exit 0".into(),
    });
    first.update(AgentEvent::Failed("Connection interrupted".into()));
    first.update(AgentEvent::Done);
    drop(first);

    let reopened = project.open(Some(&id)).unwrap();
    assert_eq!(reopened.retry_prompt(None).unwrap(), "Record the marker");
    assert!(reopened.retry_prompt(Some("unexpected")).is_err());
    let turn = reopened
        .prepare(
            "Record the marker",
            "",
            "Different instructions",
            &tool_defs(),
            true,
            None,
            hooks::Plan::default(),
            None,
        )
        .unwrap();
    assert_eq!(turn.history[0].content, "Original instructions");
    assert_eq!(turn.history.last().unwrap().content, "exit 0");
    let new_call = ai::ToolCall {
        id: "repeat".into(),
        ..call
    };
    let receipt = recovery::Receipt::find(&turn.receipts, &new_call).unwrap();
    assert_eq!(receipt.status, ToolStatus::Done);
    assert_eq!(receipt.output, "exit 0");
}

#[test]
fn cli_recovers_pending_approvals_only_after_the_user_records_an_outcome() {
    for outcome in ["Counter contains one line", "/unapplied"] {
        let project = Project::new();
        let first = project.open(None).unwrap();
        begin(&first);
        let id = first.id().to_owned();
        let (call, approval) = command(&first);
        assert!(matches!(first.authorize(&approval, false), Decision::Allow));
        drop(first); // The process exited before receiving a tool result.

        let reopened = project.open(Some(&id)).unwrap();
        assert!(reopened.retry_prompt(None).unwrap_err().contains("marker"));
        assert!(
            reopened
                .prepare(
                    "New task",
                    "",
                    "",
                    &[],
                    false,
                    None,
                    hooks::Plan::default(),
                    None
                )
                .is_err()
        );
        let original = reopened.retry_prompt(Some(outcome)).unwrap();
        drop(reopened); // The decision is saved even if the model cannot start.

        let reopened = project.open(Some(&id)).unwrap();
        assert_eq!(reopened.retry_prompt(None).unwrap(), original);
        let turn = reopened
            .prepare(
                &original,
                "",
                "",
                &tool_defs(),
                true,
                None,
                hooks::Plan::default(),
                None,
            )
            .unwrap();
        let receipt = recovery::Receipt::find(&turn.receipts, &call);
        if outcome == "/unapplied" {
            assert!(receipt.is_none());
        } else {
            let receipt = receipt.unwrap();
            assert_eq!(receipt.status, ToolStatus::Verified);
            assert!(receipt.output.contains(outcome));
        }
    }
}

#[test]
fn cli_keeps_the_final_answer_when_an_after_hook_is_interrupted() {
    let project = Project::new();
    let first = project.open(None).unwrap();
    let id = first.id().to_owned();
    let command = "printf 'once\\n' >> marker";
    first
        .prepare(
            "Record the marker",
            "Record the marker",
            "Original instructions",
            &tool_defs(),
            false,
            None,
            hooks::Plan {
                after: Some(command.into()),
                ..Default::default()
            },
            None,
        )
        .unwrap();
    first.update(AgentEvent::FinalAnswer(ChatMessage::new(
        "assistant",
        "Ready.",
    )));
    let call = ai::ToolCall {
        id: "append".into(),
        name: hooks::AFTER.into(),
        arguments: Json::object([("command", Json::String(command.into()))]).compact(),
    };
    first.update(AgentEvent::Started(call.clone()));
    let approval = approval_request(
        &ai::ToolCall {
            name: "run_command".into(),
            ..call.clone()
        },
        None,
    )
    .unwrap();
    assert!(matches!(first.authorize(&approval, false), Decision::Allow));
    drop(first);

    let reopened = project.open(Some(&id)).unwrap();
    assert!(reopened.recovering_hook());
    assert!(reopened.retry_prompt(None).unwrap_err().contains("marker"));
    let typed = reopened.retry_prompt(Some("Marker exists")).unwrap();
    let turn = reopened
        .prepare(
            &typed,
            "",
            "",
            &[],
            true,
            None,
            hooks::Plan::default(),
            None,
        )
        .unwrap();
    assert!(turn.hooks.after_ready);
    assert_eq!(turn.history.last().unwrap().content, "Ready.");
    let receipt = recovery::Receipt::find(&turn.receipts, &call).unwrap();
    assert_eq!(receipt.status, ToolStatus::Verified);
    reopened.update(AgentEvent::Done);
    assert!(!reopened.recovering_hook());
    assert!(reopened.retry_prompt(None).is_err());
}

#[test]
fn cli_stops_before_the_tool_when_recording_an_approval_fails() {
    let project = Project::new();
    let journal = project.open(None).unwrap();
    let turn = begin(&journal);
    let (_, approval) = command(&journal);
    let storage = directory(Some(&project.state), &project.root, &project.root).unwrap();
    fs::rename(&storage, storage.with_extension("parked")).unwrap();
    fs::write(&storage, "cannot write the chat here").unwrap();
    assert!(matches!(
        journal.authorize(&approval, false),
        Decision::Error(_)
    ));
    assert!(turn.cancel.is_cancelled());
    assert!(journal.finish().is_err());
}

#[test]
fn text_only_channel_rejects_saved_visuals_before_starting_a_turn() {
    let project = Project::new();
    let journal = project.open(None).unwrap();
    assert!(journal.ensure_text_history().is_ok());
    let _turn = begin(&journal);
    let mut visual = ChatMessage::new("user", "Visual tool output");
    visual
        .images
        .push(format!("data:image/png;base64,{}", "A".repeat(20000)).into());
    journal.update(AgentEvent::InternalPrompt(visual));
    journal.update(AgentEvent::FinalAnswer(ChatMessage::new(
        "assistant",
        "Complete",
    )));
    journal.update(AgentEvent::Done);
    let id = journal.id().to_owned();
    drop(journal);
    let reopened = project.open(Some(&id)).unwrap();
    let n = reopened.state().chat.messages.len();
    assert_eq!(
        reopened.ensure_text_history().unwrap_err(),
        t!("agent-image-history-unsupported")
    );
    assert_eq!(reopened.state().chat.messages.len(), n);
    assert!(reopened.state().chat.has_model_images());
}
