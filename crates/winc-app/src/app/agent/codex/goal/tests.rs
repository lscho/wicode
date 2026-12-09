use super::*;
use crate::app::snapshot::{blank_app, click, paint, shoot_if_asked};
use crate::layout::agent::HistoryAction;
use std::os::unix::fs::PermissionsExt;

const OBJECTIVE: &str = "Complete two checkpoints";

const RUNTIME: &str = r#"#!/bin/sh
cd "${0%/*}" || exit 1
report() {
    goal=$(printf '{"threadId":"goal-thread","objective":"Complete two checkpoints","status":"%s","tokenBudget":80,"tokensUsed":%s,"timeUsedSeconds":2,"updatedAt":10}' "$1" "$2")
    printf '{"jsonrpc":"2.0","id":%s,"result":{"goal":%s}}\n' "$id" "$goal"
}
started() {
    printf '{"jsonrpc":"2.0","method":"turn/started","params":{"threadId":"goal-thread","turn":{"id":"%s"}}}\n' "$1"
}
finished() {
    printf '{"jsonrpc":"2.0","method":"turn/completed","params":{"threadId":"goal-thread","turn":{"id":"%s","status":"%s"}}}\n' "$1" "$2"
}
answer() {
    printf '{"jsonrpc":"2.0","method":"item/completed","params":{"threadId":"goal-thread","turnId":"%s","item":{"id":"msg-%s","type":"agentMessage","text":"%s"}}}\n' "$1" "$1" "$2"
}
while IFS= read -r request; do
    printf '%s\n' "$request" >> goal-requests.jsonl
    id=${request#*'"id":'}
    id=${id%%,*}
    case "$request" in
        *'"method":"initialize"'*) printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{}}' ;;
        *'"method":"thread/start"'*|*'"method":"thread/resume"'*)
            if test "$WINC_GOAL_FIXTURE_MODE" = wrong-policy; then
                printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"thread":{"id":"goal-thread"},"sandbox":{"type":"readOnly"},"approvalPolicy":"never"}}'
            else
                printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"thread":{"id":"goal-thread"},"sandbox":{"type":"workspaceWrite"},"approvalPolicy":"on-request"}}'
            fi ;;
        *'"method":"model/list"'*) printf '%s\n' '{"jsonrpc":"2.0","id":4,"result":{"data":[]}}' ;;
        *'"method":"thread/goal/get"'*)
            if test -f goal-status; then
                IFS= read -r status < goal-status
                report "$status" 19
            else
                printf '{"jsonrpc":"2.0","id":%s,"result":{"goal":null}}\n' "$id"
            fi ;;
        *'"method":"thread/goal/clear"'*)
            printf '{"jsonrpc":"2.0","id":%s,"result":{"cleared":true}}\n' "$id" ;;
        *'"method":"thread/goal/set"'*'"status":"active"'*)
            tokens=19
            case "$request" in *'"objective":'*) tokens=0 ;; esac
            printf 'active\n' > goal-status
            report active "$tokens"
            started goal-turn-one
            if test "$WINC_GOAL_FIXTURE_MODE" != pause; then
                printf '%s\n' '{"jsonrpc":"2.0","method":"thread/goal/cleared","params":{"threadId":"another-thread"}}'
                answer goal-turn-one 'First checkpoint checked.'
                finished goal-turn-one completed
                started goal-turn-two
                answer goal-turn-two 'Second checkpoint checked.'
                finished goal-turn-two completed
                printf 'complete\n' > goal-status
                printf '%s\n' '{"jsonrpc":"2.0","method":"thread/goal/updated","params":{"threadId":"goal-thread","goal":{"threadId":"goal-thread","objective":"Complete two checkpoints","status":"complete","tokenBudget":80,"tokensUsed":19,"timeUsedSeconds":2,"updatedAt":10}}}'
            fi ;;
        *'"method":"thread/goal/set"'*'"status":"paused"'*)
            printf 'paused\n' > goal-status
            report paused 19
            finished goal-turn-one interrupted ;;
    esac
done
"#;

fn fixture(dir: &Path) -> PathBuf {
    let path = dir.join("codex");
    std::fs::write(&path, RUNTIME).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

#[test]
fn native_goal_runs_multiple_turns_and_reopens_with_its_budget() {
    let workspace = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let commands = tempfile::tempdir().unwrap();
    fixture(commands.path());
    let root = workspace.path().canonicalize().unwrap();
    let open = || {
        let mut app = blank_app(true);
        app.store.state_path = Some(state.path().join("state.json"));
        app.format.formatter = winc_editor::format::Formatter::with_vars(vec![(
            "PATH".into(),
            commands.path().as_os_str().into(),
        )]);
        app.open_folder_now(&root);
        app.show_agent_tab();
        app.terminal.width = 330.0;
        app
    };
    let mut app = open();
    app.new_codex_chat();
    app.agent
        .chat
        .input
        .set_text(&format!("/goal --budget 80 {OBJECTIVE}"));
    app.submit_agent();
    let state = app.agent.chat.goal_progress().unwrap();
    assert_eq!(
        (&*state.status, state.tokens, state.budget),
        ("complete", 19, Some(80))
    );
    let history: Vec<_> = app
        .agent
        .chat
        .messages
        .iter()
        .map(|m| m.text.as_str())
        .collect();
    assert!(
        history.contains(&"First checkpoint checked.")
            && history.contains(&"Second checkpoint checked.")
    );
    paint(&mut app);
    let hit = app
        .hits
        .agent
        .history
        .iter()
        .find_map(|(rect, action)| matches!(action, HistoryAction::GoalDetails).then_some(*rect))
        .unwrap();
    shoot_if_asked(&mut app, "agent-native-goal");
    click(&mut app, (hit.x + hit.w / 2.0, hit.y + hit.h / 2.0));
    let detail = app
        .editor
        .active()
        .unwrap()
        .text()
        .rope()
        .unwrap()
        .to_string();
    assert!(detail.contains(OBJECTIVE) && detail.contains("19 / 80"));
    assert!(detail.contains(&t!("agent-goal-accounting", seconds = 2)));
    let session = app.agent.chat.session_id().to_owned();
    drop(app);

    let mut app = open();
    app.open_agent_chat(&session).unwrap();
    assert_eq!(app.agent.chat.goal_progress().unwrap().status, "complete");
    for command in ["/goal", "/goal clear"] {
        app.agent.chat.input.set_text(command);
        app.submit_agent();
    }
    assert!(app.agent.chat.goal_progress().is_none());
    let entries = std::fs::read_to_string(commands.path().join("goal-requests.jsonl")).unwrap();
    let requests: Vec<_> = entries
        .lines()
        .map(|line| Json::parse(line).unwrap())
        .collect();
    let by_method = |method| {
        requests
            .iter()
            .filter(|m| get(m, "method") == method)
            .count()
    };
    assert_eq!(by_method("thread/start"), 1);
    assert_eq!(by_method("turn/start"), 0); // The native goal started both turns.
    assert_eq!(by_method("thread/resume"), 0); // Reading and clearing use the persisted ID directly.
    let set = requests
        .iter()
        .find(|m| get(m, "method") == "thread/goal/set")
        .unwrap()
        .get("params")
        .unwrap();
    assert_eq!(get(set, "origin"), "user");
    assert_eq!(set.get("tokenBudget").and_then(Json::as_number), Some(80.0));
}

#[test]
fn native_goal_pause_keeps_the_same_thread_and_runtime_budget() {
    let workspace = tempfile::tempdir().unwrap();
    let runtime = fixture(workspace.path());
    let mut command = std::process::Command::new(runtime);
    command
        .current_dir(workspace.path())
        .env("WINC_GOAL_FIXTURE_MODE", "pause");
    let (control, controls) = mpsc::channel();
    let (_, steering) = mpsc::channel();
    let states = Mutex::new(Vec::new());
    let emit = |event| {
        if let AgentEvent::GoalProgress {
            progress: Some(goal),
            ..
        } = event
        {
            if goal.active() {
                control.send(Request::Pause).unwrap();
            }
            states.lock().unwrap().push(goal);
        }
    };
    let turn = Turn {
        session: Session::default(),
        root: workspace.path().to_path_buf(),
        prompt: String::new(),
        images: vec![],
        scope: permissions::Scope::default(),
        action: Some(Action::Goal(Request::Set {
            objective: OBJECTIVE.into(),
            budget: Some(80),
        })),
        tracking: None,
        goal_commands: Some(controls),
        native_review: None,
    };
    turn.exchange(
        &mut command,
        &Cancel::default(),
        steering,
        &emit,
        &|_| Decision::Deny,
        None,
    )
    .unwrap();
    let states = states.into_inner().unwrap();
    assert_eq!(
        states
            .iter()
            .map(|goal| goal.status.as_str())
            .collect::<Vec<_>>(),
        ["active", "paused"]
    );
    assert_eq!(states[1].budget, Some(80));
    let path = workspace.path().join("goal-requests.jsonl");
    let log = std::fs::read_to_string(&path).unwrap();
    assert!(log.contains(r#""origin":"user","status":"paused","threadId":"goal-thread""#));

    let resume = Turn {
        session: Session {
            thread: Some("goal-thread".into()),
            ..Session::default()
        },
        action: Some(Action::Goal(Request::Resume)),
        goal_commands: None,
        native_review: None,
        ..turn
    };
    command.env("WINC_GOAL_FIXTURE_MODE", "wrong-policy");
    let (_, steering) = mpsc::channel();
    let error = resume
        .exchange(
            &mut command,
            &Cancel::default(),
            steering,
            &|_| {},
            &|_| Decision::Deny,
            None,
        )
        .unwrap_err();
    assert_eq!(error, t!("agent-permissions-runtime-mismatch"));
    let rejected = std::fs::read_to_string(&path).unwrap();
    assert!(!rejected[log.len()..].contains(r#""status":"active""#));
    assert_eq!(
        std::fs::read_to_string(workspace.path().join("goal-status")).unwrap(),
        "paused\n"
    );

    command.env_remove("WINC_GOAL_FIXTURE_MODE");
    let (_, steering) = mpsc::channel();
    let states = Mutex::new(Vec::new());
    resume
        .exchange(
            &mut command,
            &Cancel::default(),
            steering,
            &|event| {
                if let AgentEvent::GoalProgress {
                    thread,
                    progress: Some(progress),
                    ..
                } = event
                {
                    assert_eq!(thread.as_deref(), Some("goal-thread"));
                    states.lock().unwrap().push(progress);
                }
            },
            &|_| Decision::Deny,
            None,
        )
        .unwrap();
    let states = states.into_inner().unwrap();
    assert_eq!(
        (&*states[0].status, states[0].tokens, states[0].budget),
        ("active", 19, Some(80))
    );
    assert_eq!(states.last().unwrap().status, "complete");
    let final_log = std::fs::read_to_string(path).unwrap();
    let activated = final_log[rejected.len()..]
        .lines()
        .find(|line| line.contains(r#""status":"active""#))
        .and_then(Json::parse)
        .unwrap();
    let params = activated.get("params").unwrap();
    assert_eq!(get(params, "threadId"), "goal-thread");
    assert!(params.get("objective").is_none() && params.get("tokenBudget").is_none());
}
