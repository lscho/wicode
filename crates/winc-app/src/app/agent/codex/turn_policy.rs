use super::*;

pub(crate) const APPROVAL_REVIEW: &str = "review_approval";

pub(super) fn approval_review(
    params: &Json,
    started: bool,
    pending: &mut BTreeSet<String>,
    emit: &dyn Fn(AgentEvent),
) {
    let id = get(params, "reviewId");
    if id.is_empty() || id.len() > 512 {
        return;
    }
    let id = format!("approval:{id}");
    if pending.insert(id.clone()) {
        let action = params
            .get("action")
            .map(|action| get(action, "type"))
            .unwrap_or_default();
        let args = Json::object([
            ("action", s(action)),
            ("item", s(get(params, "targetItemId"))),
        ]);
        emit(AgentEvent::Started(ai::ToolCall {
            id: id.clone(),
            name: APPROVAL_REVIEW.into(),
            arguments: truncate(&args.compact()),
        }));
    }
    if !started {
        pending.remove(&id);
        let review = params.get("review").unwrap_or(&Json::Null);
        let status = match get(review, "status") {
            "approved" => ToolStatus::Done,
            "denied" => ToolStatus::Denied,
            "timedOut" => ToolStatus::Failed,
            _ => ToolStatus::Interrupted,
        };
        emit(AgentEvent::Result {
            id: id.clone(),
            status,
            wire: ChatMessage::tool_result(&id, ""),
            output: truncate(get(review, "rationale")),
        });
    }
}

impl Turn {
    pub(super) fn check_turn_policy(&self, response: &Json, goal: bool) -> Result<(), String> {
        let scope = self.scope();
        if !scope.workspace_restricted() && !scope.auto_review() && !scope.full_access() && !goal {
            return Ok(());
        }
        let policy = response.get("sandbox").unwrap_or(&Json::Null);
        let sandbox = if scope.read_only() {
            "readOnly"
        } else if scope.full_access() {
            "dangerFullAccess"
        } else {
            "workspaceWrite"
        };
        let matches = get(policy, "type") == sandbox
            && get(response, "approvalPolicy") == scope.approval_policy();
        let reviewer = !scope.auto_review()
            || matches!(
                get(response, "approvalsReviewer"),
                "auto_review" | "guardian_subagent"
            );
        let workspace = !(scope.workspace_restricted() || scope.auto_review())
            || self.workspace_matches(policy, response);
        (matches && reviewer && workspace)
            .then_some(())
            .ok_or_else(|| t!("agent-permissions-runtime-mismatch").to_owned())
    }

    fn workspace_matches(&self, policy: &Json, response: &Json) -> bool {
        let cwd = winc_backend::native_lossy(&self.root);
        let only_project =
            |roots: &[Json]| roots.iter().all(|root| root.as_str() == Some(cwd.as_ref()));
        policy.get("networkAccess").and_then(Json::as_bool) == Some(self.scope().network_access())
            && policy.get("excludeSlashTmp").and_then(Json::as_bool) == Some(true)
            && policy.get("excludeTmpdirEnvVar").and_then(Json::as_bool) == Some(true)
            && policy
                .get("writableRoots")
                .and_then(Json::as_array)
                .is_some_and(only_project)
            && response
                .get("runtimeWorkspaceRoots")
                .and_then(Json::as_array)
                .is_some_and(|roots| !roots.is_empty() && only_project(roots))
    }
}

pub(super) fn sandbox_policy(scope: permissions::Scope) -> Json {
    if scope.read_only() {
        return Json::object([
            ("type", s("readOnly")),
            ("networkAccess", Json::Bool(false)),
        ]);
    }
    if scope.full_access() {
        return Json::object([("type", s("dangerFullAccess"))]);
    }
    Json::object([
        ("type", s("workspaceWrite")),
        ("writableRoots", Json::Array(Vec::new())),
        ("networkAccess", Json::Bool(scope.network_access())),
        ("excludeSlashTmp", Json::Bool(true)),
        ("excludeTmpdirEnvVar", Json::Bool(true)),
    ])
}

#[cfg(test)]
#[test]
fn native_auto_review_adds_a_single_card_with_the_decision_rationale() {
    let mut pending = BTreeSet::new();
    let chat = std::cell::RefCell::new(AgentChat::default());
    let emit = |event| chat.borrow_mut().update(event);
    let started =
        Json::parse(r#"{"reviewId":"check-1","targetItemId":"shell","action":{"type":"command"}}"#)
            .unwrap();
    let finished = Json::parse(r#"{"reviewId":"check-1","review":{"status":"denied","rationale":"Outside the confirmed scope."}}"#).unwrap();
    approval_review(&started, true, &mut pending, &emit);
    approval_review(&started, true, &mut pending, &emit);
    approval_review(&finished, false, &mut pending, &emit);
    assert!(pending.is_empty());
    let chat = chat.borrow();
    assert_eq!(chat.messages.len(), 1);
    let row = &chat.messages[0];
    assert_eq!(row.text, "Outside the confirmed scope.");
    assert!(
        matches!(&row.role, Role::Tool(tool) if tool.call.name == APPROVAL_REVIEW && tool.status == ToolStatus::Denied && tool.shows_output_when_collapsed())
    );
}
