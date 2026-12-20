//! Project chats and the local agent tool engine.
#![allow(clippy::disallowed_methods, reason = "文件工具和会话存储访问本地路径")]

mod activity;
use activity::ReadKind;
pub(crate) use activity::{ActivityHistory, ReadCommand, StepKind};
mod branching;
mod checkpoint;
pub(in crate::app) use checkpoint::WorkspaceWrite;
mod commands;
mod comments;
pub use comments::DiffCommentAnchor;
mod compaction;
mod context;
pub(crate) mod delegation;
mod events;
mod files;
mod goals;
pub(crate) use goals::Progress as AgentGoalProgress;
pub(crate) mod headless;
pub(crate) mod history;
mod hooks;
pub(crate) mod images;
mod job;
use job::agent_job;
pub(crate) mod logs;
mod mcp;
pub(crate) use mcp::ToolLabel as McpToolLabel;
pub(crate) use mcp::elicitation;
pub(crate) use mcp::media;
pub(crate) use mcp::resources;
mod memory;
mod model_loading;
mod model_prompt;
mod models;
use model_prompt::{system_prompt, tool_defs};
pub(crate) use models::AgentThinking;
mod panel;
mod permissions;
mod progress;
pub(crate) use permissions::Profile as AgentPermission;
use permissions::approval_request;
pub(crate) use progress::WaitingStatus;
pub(crate) mod questions;
mod recovery;
mod review;
mod selection;
mod sessions;
mod skills;
pub(in crate::app) mod symbols;
mod tabs;
mod tasks;
#[cfg(test)]
mod test_server;
use files::{Buffers, Change, Decision, Edit, Files};
use std::sync::Arc;
pub(crate) use tasks::AgentTask;
pub use tasks::TaskTarget;
mod transcript;
mod undo;
mod visual;
pub(crate) use undo::changed_file_count;
mod web_search;
mod worktree;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use winc_config::{Json, ThinkingLevel};
use winc_i18n::t;

use super::agent_skills::Skill;
use super::{App, UserEvent};
use winc_editor::ai::{self, ChatMessage, Endpoint, ToolDef};
use winc_editor::git::ChatCheckout;
use winc_editor::shell::{AgentCommandPolicy, Cancel, Shell};
use winc_i18n::{Locale, locale};

use crate::field::TextField;

/// 一轮对话中最多允许的工具调用次数。
///
/// 防止模型在工具之间反复循环而长时间占用后台线程。
const MAX_TOOLS: usize = 256;
/// 工具结果中单个文件最多发送给模型的字节数。
const FILE_LIMIT: usize = 64 << 10;
/// 服务未公开模型窗口时，内置引擎采用的输入预算。
const HISTORY_TOKENS: usize = 48_000;
/// 历史里最多保留多少条消息。
const HISTORY_MESSAGES: usize = 24;
/// 命令最长运行多久。
const COMMAND_TIMEOUT: Duration = Duration::from_secs(120);
/// 等待中的审批：编号 → 回传决定的通道。界面按编号批准或拒绝，后台的对话线程正在等它。
static APPROVALS: Mutex<BTreeMap<u64, std::sync::mpsc::Sender<Decision>>> =
    Mutex::new(BTreeMap::new());
/// 下一个审批编号。
static NEXT_TICKET: AtomicU64 = AtomicU64::new(1);

/// 后台请求界面批准的一次调用。
#[derive(Debug, Clone)]
pub(crate) struct ApprovalRequest {
    /// Set only by the visual tool after validating the project file and capture mode.
    pub(crate) project_visual: bool,
    pub(crate) command_review: Option<permissions::CommandReview>,
    pub(crate) call_id: String,
    /// 工具名。
    pub(crate) tool: String,
    /// 一行说明：要做什么。
    pub(crate) title: String,
    /// 具体内容：命令行或文件路径。
    pub(crate) detail: String,
    pub(crate) choices: Vec<questions::Choice>,
    /// 写入文件的改动预览；其他工具为空。
    pub(crate) diff: Vec<DiffLine>,
    pub(crate) edit: Option<Arc<Edit>>,
    pub(crate) elicitation: Option<elicitation::Request>,
}

/// 回传一次审批的决定；没有等待中的编号时什么也不做。
pub(crate) fn decline_agent_approval(ticket: u64) {
    settle_approval(ticket, Decision::Deny);
}

pub(crate) fn settle_approval(ticket: u64, decision: Decision) {
    let waiting = APPROVALS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&ticket);
    if let Some(waiting) = waiting {
        let _ = waiting.send(decision);
    }
}

/// Agent 面板中打开的下拉菜单。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AgentMenu {
    /// 菜单的种类。
    pub(crate) kind: AgentMenuKind,
}

/// 下拉菜单的种类。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AgentMenuKind {
    Sessions,
    DiffComments,
    Tasks,
    Subagents,
    Actions,
    Permissions,
    ApprovalModes,
    /// 选择模型。
    Model,
    /// 选择思考级别。
    Thinking,
    /// 上下文占用的说明卡片（不列选项）。
    Context,
    /// 选择技能（工作区 `.wicode/skills` 里的）。
    Skill,
}

/// 对话占用的上下文：消息条数、估算的 token 数和上限。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ContextUsage {
    /// 消息条数。
    pub(crate) messages: usize,
    /// 估算的 token 数（含输入框里还没提交的文字）。
    pub(crate) tokens: usize,
    /// 模型的上下文上限（token）。
    pub(crate) limit: usize,
    pub(crate) source: Option<winc_config::ContextWindowSource>,
}

/// 一条对话消息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Message {
    /// 消息的角色。
    pub(crate) role: Role,
    /// 消息文字。
    pub(crate) text: history::text::Text,
}

/// 消息的角色。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Role {
    /// 用户。
    User,
    UserWithImages(Arc<[images::SentImage]>),
    /// 模型。
    Assistant,
    Review(Arc<review::Report>),
    Partial,
    /// 工具调用从开始到结束占用同一张卡片。
    Tool(Activity),
    /// 执行状态或错误。
    Notice,
}

impl Message {
    pub(crate) fn is_user(&self) -> bool {
        matches!(self.role, Role::User | Role::UserWithImages(_))
    }

    pub(crate) fn sent_images(&self) -> &[images::SentImage] {
        match &self.role {
            Role::UserWithImages(images) => images,
            _ => &[],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum ToolStatus {
    Running,
    Done,
    Verified,
    Uncertain,
    Failed,
    Denied,
    Blocked,
    Interrupted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Activity {
    pub(crate) call: ai::ToolCall,
    pub(crate) status: ToolStatus,
    pub(crate) expanded: bool,
    pub(crate) history: ActivityHistory,
}

pub(crate) fn visible_text(text: &str, streaming: bool) -> String {
    let visible = ai::without_thinking(text);
    let trimmed = visible.trim();
    if streaming && ("<think>".starts_with(trimmed) || "<tool>".starts_with(trimmed)) {
        return String::new();
    }
    transcript::tool_blocks(visible, streaming).0
}

/// UI events and provider history carry typed calls; neither is reconstructed from display text.
#[derive(Debug, Clone)]
pub(crate) enum AgentEvent {
    SymbolQuery(symbols::Query),
    DiagnosticsQuery(symbols::DiagnosticsQuery),
    Delta(String),
    ModelActivity(ai::ModelActivity),
    ReviewingCommand(bool),
    Answer(ChatMessage),
    FinalAnswer(ChatMessage),
    AwaitingChildren(ChatMessage),
    Rechecking(ChatMessage),
    Started(ai::ToolCall),
    McpStarted(ai::ToolCall, McpToolLabel),
    McpMedia(String, mcp::media::Media),
    McpTools(Vec<String>),
    McpDiscovery(String),
    McpInventory(String),
    Delegated {
        call: String,
        snapshot: Arc<delegation::Snapshot>,
        control: Option<delegation::Control>,
    },
    ChildUsage(usize, bool),
    ChildGuidanceSkipped(String),
    Log(String, String),
    CommandResult(logs::CommandResult),
    CommandOutput {
        id: String,
        preview: String,
        record: Option<logs::Record>,
    },
    Changed(Change),
    Checkpoint(Vec<Change>),
    CheckpointWarning(String),
    FilesReady,
    Result {
        id: String,
        status: ToolStatus,
        wire: ChatMessage,
        output: String,
    },
    ModelRetry(String),
    GoalProgress {
        progress: Option<AgentGoalProgress>,
        report: bool,
    },
    InternalPrompt(ChatMessage),
    Sources(Vec<(String, String)>),
    Usage(usize),
    Estimate(usize),
    Compacted(usize, ChatMessage),
    Plan(String),
    ReviewReport(Arc<review::Report>),
    Steered(String),
    Notice(String),
    Failed(String),
    Done,
}

/// 文本约定 `<tool>{json}</tool>` 里解析出的一个请求。
#[derive(Debug, Clone, PartialEq)]
struct ParsedCall {
    /// 工具名。
    name: String,
    /// 工具参数所在的 JSON 对象。
    args: Json,
}

/// 估算一段文字的 token 数：ASCII 约四个字符一个，其他文字（中日韩等）一个字一个。
///
/// 用于估算请求预算和面板中的上下文占用。
fn estimate_tokens(text: &str) -> usize {
    text.chars()
        .map(|c| if c.is_ascii() { 1 } else { 4 })
        .sum::<usize>()
        .div_ceil(4)
}

/// Agent 面板的状态。
#[derive(Debug)]
pub(crate) struct AgentState {
    /// 辅助栏中有没有智能助手这个标签。
    pub(crate) open: bool,
    /// 正在显示智能助手（而不是同一面板里的终端或别的辅助标签）。
    pub(crate) in_panel: bool,
    /// 在编辑区右侧（`true`）还是下方。
    pub(crate) right: bool,
    pub(crate) menu: Option<AgentMenu>,
    pub(crate) menu_scroll: usize,
    pub(crate) skill_cursor: usize,
    search: Option<sessions::Search>,
    pub(crate) chat: AgentChat,
    pub(crate) tasks: tasks::TaskList,
    pub(crate) images: images::HistoryImages,
    turn_review: Option<undo::TurnReview>,
    log_read: Option<logs::ReadRequest>,
    model_loading: Option<model_loading::Loading>,
}

impl Default for AgentState {
    fn default() -> Self {
        Self {
            open: false,
            in_panel: false,
            right: true,
            menu: None,
            menu_scroll: 0,
            skill_cursor: 0,
            search: None,
            chat: AgentChat::default(),
            tasks: Default::default(),
            images: Default::default(),
            turn_review: None,
            log_read: None,
            model_loading: None,
        }
    }
}

#[derive(Debug)]
pub(crate) struct AgentChat {
    /// 对话记录。
    pub(crate) messages: Vec<Message>,
    pub(crate) folded_code: BTreeMap<usize, BTreeSet<usize>>,
    pub(crate) toggled_details: BTreeMap<usize, BTreeSet<usize>>,
    wire: Vec<ChatMessage>,
    branches: branching::Branches,
    recovery: Option<recovery::Recovery>,
    sessions: sessions::Sessions,
    scratch_store: Option<Arc<tempfile::TempDir>>,
    file_events: Option<std::sync::mpsc::Receiver<AgentEvent>>,
    worktree: Option<winc_editor::git::ChatWorktree>,
    /// An associated worktree can be parked while this same chat runs locally.
    checkout: ChatCheckout,
    worktree_preview: Option<(String, String)>,
    child_preview: Option<worktree::ChildPreview>,
    worktree_result: Option<std::sync::mpsc::Receiver<Result<worktree::Outcome, String>>>,
    handoff_guard: Option<worktree::HandoffGuard>,
    goal: Option<AgentGoalProgress>,
    goal_commands: Option<std::sync::mpsc::Sender<goals::Request>>,
    child_controls: BTreeMap<String, delegation::Control>,
    pub(crate) usage: Option<usize>,
    estimate: usize,
    plan_row: Option<usize>,
    patch: String,
    sources: Vec<(String, String)>,
    steering: Option<std::sync::mpsc::Sender<String>>,
    pending: Vec<String>,
    diff_comments: Vec<comments::DiffComment>,
    pub(crate) changes: Vec<Change>,
    pub(crate) scroll_max: f32,
    pub(crate) layout: crate::layout::agent::HistoryLayout,
    /// 底部输入框。
    pub(crate) input: TextField,
    pub(crate) draft_images: Vec<images::SentImage>,
    reply_draft: Option<TextField>,
    /// 消息列表的滚动位置（逻辑像素）。
    pub(crate) scroll: f32,
    /// 正在进行的对话：编号与取消句柄。
    running: Option<(u64, Cancel)>,
    turn_scope: permissions::Scope,
    turn_start: usize,
    final_reply: bool,
    /// The turn still has output to produce and has yet to show a streaming reply.
    output_pending: bool,
    progress: progress::Progress,
    /// 当前流式回答的行。工具、计划和补充指令可以先于回答结束到达。
    pub(crate) streaming: Option<usize>,
    /// Most recent recoverable runtime error, visible while this turn retries.
    pub(crate) retry_reason: Option<String>,
    /// 工作区里的技能，打开面板和每次提交前读取。
    pub(crate) skills: Vec<super::agent_skills::Skill>,
    /// 等待用户批准的调用。
    pub(crate) approval: Option<Approval>,
}

/// 等待用户批准的调用：批准之后命令才会运行、文件才会写入。
#[derive(Debug, Clone)]
pub(crate) struct Approval {
    pub(crate) call_id: String,
    /// 批准后回传用的编号。
    pub(crate) ticket: u64,
    /// 工具名。
    pub(crate) tool: String,
    /// 一行说明：要做什么。
    pub(crate) title: String,
    /// 具体内容：命令行或文件路径。
    pub(crate) detail: String,
    pub(crate) choices: Vec<questions::Choice>,
    /// 写入文件的改动预览；其他工具为空。
    pub(crate) diff: Vec<DiffLine>,
    pub(crate) edit: Option<Arc<Edit>>,
    pub(crate) elicitation: Option<elicitation::Request>,
}

impl Approval {
    pub(crate) fn mcp_call(&self) -> bool {
        mcp::is_tool(&self.tool)
    }

    pub(crate) fn needs_text(&self) -> bool {
        matches!(self.tool.as_str(), "request_input" | "mcp_form")
    }

    pub(crate) fn opens_url(&self) -> bool {
        self.browser_login() || self.tool == "mcp_url"
    }

    pub(crate) fn browser_login(&self) -> bool {
        self.tool == "mcp_login"
    }
}

/// 改动预览的一行的种类。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DiffKind {
    /// 新增的行。
    Added,
    /// 删除的行。
    Removed,
    /// 还有更多改动没有列出。
    More,
}

/// 改动预览的一行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DiffLine {
    /// 这一行是新增、删除还是省略提示。
    pub(crate) kind: DiffKind,
    /// 行内容。
    pub(crate) text: String,
}

impl Default for AgentChat {
    fn default() -> Self {
        Self {
            messages: Vec::new(),
            folded_code: BTreeMap::new(),
            toggled_details: BTreeMap::new(),
            wire: Vec::new(),
            branches: Default::default(),
            recovery: None,
            sessions: Default::default(),
            scratch_store: None,
            file_events: None,
            worktree: None,
            checkout: ChatCheckout::Local,
            worktree_preview: None,
            child_preview: None,
            worktree_result: None,
            handoff_guard: None,
            goal: None,
            goal_commands: None,
            child_controls: BTreeMap::new(),
            usage: None,
            estimate: 0,
            plan_row: None,
            patch: String::new(),
            sources: Vec::new(),
            steering: None,
            pending: Vec::new(),
            diff_comments: Vec::new(),
            changes: Vec::new(),
            scroll_max: 0.0,
            layout: Default::default(),
            input: TextField::multiline(),
            draft_images: Vec::new(),
            reply_draft: None,
            scroll: 0.0,
            running: None,
            turn_scope: permissions::Scope::default(),
            turn_start: 0,
            final_reply: false,
            output_pending: false,
            progress: Default::default(),
            streaming: None,
            retry_reason: None,
            skills: Vec::new(),
            approval: None,
        }
    }
}

impl AgentChat {
    pub(crate) fn goal_progress(&self) -> Option<&AgentGoalProgress> {
        self.goal.as_ref()
    }

    /// 是否正在等待模型或执行工具。
    pub(crate) fn running(&self) -> bool {
        self.running.is_some()
    }

    /// 开始一次对话，返回本次编号和取消句柄。
    pub(crate) fn begin(&mut self) -> (u64, Cancel) {
        let id = NEXT_TICKET.fetch_add(1, Ordering::Relaxed);
        let cancel = Cancel::default();
        self.plan_row = None;
        self.retry_reason = None;
        self.turn_start = self.messages.len();
        self.final_reply = false;
        self.output_pending = true;
        self.progress = Default::default();
        self.running = Some((id, cancel.clone()));
        (id, cancel)
    }

    pub(crate) fn owns_turn(&self, id: u64) -> bool {
        self.running
            .as_ref()
            .is_some_and(|(active, _)| *active == id)
    }

    fn recover_steering(&mut self) {
        self.steering = None;
        self.goal_commands = None;
        if !self.pending.is_empty() {
            let draft = std::mem::take(&mut self.pending)
                .into_iter()
                .chain(std::iter::once(self.input.text().to_owned()))
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
            self.input.set_text(&draft);
        }
    }

    /// 取消正在进行的对话。
    pub(crate) fn cancel(&mut self) {
        self.interrupt_delegation();
        self.retry_reason = None;
        self.worktree_result = None;
        self.handoff_guard = None;
        if let Some((_, cancel)) = self.running.take() {
            cancel.cancel();
        }
        if self.goal_commands.is_some()
            && let Some(goal) = &mut self.goal
        {
            goal.pause();
        }
        if let Some(approval) = self.approval.take() {
            settle_approval(approval.ticket, Decision::Deny);
        }
        self.restore_question_draft();
        self.finish_partial_reply();
        self.append_sources();
        self.recover_steering();
        transcript::close_pending(&mut self.wire);
        for message in &mut self.messages {
            if let Role::Tool(tool) = &mut message.role
                && tool.status == ToolStatus::Running
            {
                tool.status = ToolStatus::Interrupted;
            }
        }
    }

    pub(super) fn finish_partial_reply(&mut self) {
        if let Some(i) = self.streaming.take()
            && let Some(row) = self.messages.get_mut(i)
        {
            row.text = visible_text(&row.text, true).into();
            row.role = Role::Partial;
            self.layout.content_changed(i);
        }
    }
}

/// 从 `/技能名 内容` 拆出真正发给模型的话和要启用的技能下标；不匹配时原样返回、不改选择。
fn skill_command(skills: &[Skill], input: &str) -> (String, Option<usize>) {
    let Some(rest) = input.strip_prefix('/') else {
        return (input.to_owned(), None);
    };
    let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
    let (name, tail) = (&rest[..end], rest[end..].trim());
    let name = name.strip_prefix("skill:").unwrap_or(name);
    if tail.is_empty() {
        return (input.to_owned(), None);
    }
    match skills.iter().position(|skill| skill.name == name) {
        Some(index) => (tail.to_owned(), Some(index)),
        None => (input.to_owned(), None),
    }
}

/// 等界面对一次审批的回答：取消或界面消失时按拒绝处理。
fn ask_approval(
    proxy: Option<&crate::winc::WindowProxy>,
    id: u64,
    cancel: &Cancel,
    request: ApprovalRequest,
) -> Decision {
    // 测试中没有界面：一律拒绝，免得测试真的运行命令或写文件。
    let Some(proxy) = proxy else {
        return Decision::Deny;
    };
    let peer_cancel = request
        .elicitation
        .as_ref()
        .and_then(|request| request.peer_cancel.clone());
    if peer_cancel.as_ref().is_some_and(Cancel::is_cancelled) {
        return Decision::Cancel;
    }
    let ticket = NEXT_TICKET.fetch_add(1, Ordering::Relaxed);
    let (sender, receiver) = std::sync::mpsc::channel::<Decision>();
    APPROVALS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(ticket, sender);
    if proxy
        .send_event(UserEvent::AgentApproval(id, ticket, Box::new(request)))
        .is_err()
    {
        settle_approval(ticket, Decision::Deny);
    }
    let mut allow = Decision::Deny;
    loop {
        if peer_cancel.as_ref().is_some_and(Cancel::is_cancelled) {
            allow = Decision::Cancel;
            break;
        }
        if cancel.is_cancelled() {
            break;
        }
        match receiver.recv_timeout(Duration::from_millis(100)) {
            Ok(answer) => {
                allow = answer;
                break;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    APPROVALS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&ticket);
    allow
}

fn describe_stream_error(error: &ai::AiError, endpoint: &Endpoint) -> String {
    use winc_editor::http::SendError;
    match (error, endpoint.stream_idle_timeout) {
        (ai::AiError::Send(SendError::Timeout), Some(seconds)) => {
            t!("agent-error-stream-idle", seconds = seconds).to_owned()
        }
        (ai::AiError::Send(SendError::Timeout | SendError::Curl { code: Some(28), .. }), None) => {
            t!("agent-error-stream-legacy", seconds = endpoint.timeout).to_owned()
        }
        _ => describe_ai_error(error),
    }
}

/// 描述模型调用失败的原因。
fn describe_ai_error(error: &ai::AiError) -> String {
    use winc_editor::http::SendError;
    match error {
        ai::AiError::Send(SendError::Timeout | SendError::Curl { code: Some(28), .. }) => {
            t!("agent-error-timeout").to_owned()
        }
        ai::AiError::Send(SendError::Cancelled) => t!("agent-error-cancelled").to_owned(),
        ai::AiError::Send(SendError::Spawn(_)) => t!("agent-error-spawn").to_owned(),
        ai::AiError::Send(SendError::Curl { stderr, .. }) => {
            t!("agent-error-request", error = stderr.as_str()).to_owned()
        }
        ai::AiError::Send(SendError::Invalid) => t!("agent-error-invalid").to_owned(),
        ai::AiError::Send(SendError::TooLarge) => t!("agent-error-large").to_owned(),
        ai::AiError::Status(code, message) => t!(
            "agent-error-status",
            code = *code,
            error = message.as_deref().unwrap_or("")
        )
        .to_owned(),
        ai::AiError::Empty => t!("agent-error-empty").to_owned(),
        ai::AiError::Incomplete => t!("agent-error-incomplete").to_owned(),
    }
}

/// 从模型回答中解析工具请求，返回去掉工具块后的文字和请求列表。
fn parse_tools(reply: &str) -> (String, Vec<ParsedCall>) {
    transcript::tool_blocks(reply, false)
}

/// 在工作区内解析路径：拒绝绝对路径和 `..`，不允许逃出根目录。
fn safe_path(root: &Path, relative: &str) -> Result<PathBuf, String> {
    let rel = files::relative(relative)?;
    let dir = cap_std::fs::Dir::open_ambient_dir(root, cap_std::ambient_authority())
        .map_err(|e| e.to_string())?;
    let actual = dir.canonicalize(&rel).map_err(|e| e.to_string())?;
    Ok(root.join(actual))
}

/// 解析过的工具参数。
struct ToolArgs(Json);

impl ToolArgs {
    /// 解析调用的参数文本；解析不出时按空对象处理，取值都给缺省。
    fn parse(call: &ai::ToolCall) -> Self {
        Self(Json::parse(&call.arguments).unwrap_or(Json::Null))
    }

    /// 取字符串参数。
    fn string(&self, key: &str) -> Option<String> {
        self.0.get(key).and_then(Json::as_str).map(str::to_owned)
    }

    /// 取数字参数并限制在 `max` 以内。
    fn number(&self, key: &str, default: usize, max: usize) -> usize {
        self.0
            .get(key)
            .and_then(Json::as_number)
            .map(|n| n.max(0.0) as usize)
            .unwrap_or(default)
            .min(max)
    }
}

/// 这次调用是否需要用户批准；需要时给出审批卡片的内容。
/// 改动预览最多列出几行增删。
const DIFF_LINES: usize = 12;

/// 比较新旧内容：相同的开头和结尾之间的段落逐行标出，太长时只列前后各几行。
fn diff_lines(old: &str, new: &str) -> Vec<DiffLine> {
    let before = old.lines().collect::<Vec<_>>();
    let after = new.lines().collect::<Vec<_>>();
    let prefix = before
        .iter()
        .zip(&after)
        .take_while(|(old, new)| old == new)
        .count();
    let suffix = before[prefix..]
        .iter()
        .rev()
        .zip(after[prefix..].iter().rev())
        .take_while(|(old, new)| old == new)
        .count();
    let removed = &before[prefix..before.len() - suffix];
    let added = &after[prefix..after.len() - suffix];
    let mut lines = Vec::new();
    for line in removed.iter().take(DIFF_LINES) {
        lines.push(DiffLine {
            kind: DiffKind::Removed,
            text: (*line).to_owned(),
        });
    }
    for line in added.iter().take(DIFF_LINES) {
        lines.push(DiffLine {
            kind: DiffKind::Added,
            text: (*line).to_owned(),
        });
    }
    if removed.len() > DIFF_LINES || added.len() > DIFF_LINES {
        let rest =
            removed.len().saturating_sub(DIFF_LINES) + added.len().saturating_sub(DIFF_LINES);
        lines.push(DiffLine {
            kind: DiffKind::More,
            text: format!("… {}", t!("agent-diff-more", count = rest)),
        });
    }
    lines
}

/// 按名称执行工具；失败时返回给模型的说明。
type Execution = Result<Option<(String, Option<Change>)>, String>;

#[allow(
    clippy::too_many_arguments,
    reason = "工具执行需要共享命令权限、审批和输出回调"
)]
fn execute(
    files: &mut Files,
    shell: &Shell,
    call: &ai::ToolCall,
    cancel: &Cancel,
    command_policy: impl Into<permissions::Run>,
    ask: &impl Fn(ApprovalRequest) -> Decision,
    log: Arc<dyn Fn(String) + Send + Sync>,
    emit: &impl Fn(AgentEvent),
) -> Execution {
    let args = ToolArgs::parse(call);
    let guidance = tool_guidance(files, &args)?;
    if !guidance.is_empty() && matches!(call.name.as_str(), "write_file" | "edit_file") {
        return Ok(Some((
            format!(
                "Read these newly discovered project instructions and submit the edit again if appropriate.\n{guidance}"
            ),
            None,
        )));
    }
    if matches!(call.name.as_str(), "write_file" | "edit_file") {
        let edit = files.prepare(call)?;
        return apply_edit(files, call, edit, cancel, ask);
    }
    if cancel.is_cancelled() {
        return Err("Cancelled".into());
    }
    if let Some(request) = approval_request(call, None) {
        match ask(request) {
            Decision::Allow => {}
            Decision::Error(error) => return Err(error),
            _ => return Ok(None),
        }
    }
    let result = match call.name.as_str() {
        name if files::is_read(name) => files::page(files, call, cancel)?,
        "inspect_symbol" => symbols::inspect(files, &args, cancel, emit)?,
        "run_command" => {
            let command = args.string("command").ok_or("Missing command")?;
            let run = command_policy.into();
            let command_policy = run.policy;
            let relative = args.string("cwd").unwrap_or_default();
            let cwd = safe_path(&files.root, &relative)?;
            let timeout = Duration::from_secs(
                args.number("timeout_seconds", COMMAND_TIMEOUT.as_secs() as usize, 3600)
                    .max(1) as u64,
            );
            // A kernel-enforced read-only check cannot change the workspace.
            // Do not scan the tree or attribute concurrent edits to such a call.
            let store = match command_policy {
                AgentCommandPolicy::Probe | AgentCommandPolicy::ProjectRead => None,
                _ => files.store.as_ref(),
            };
            let output = checkpoint::observe(&files.root, store, cancel, emit, || {
                let command = run.checked_command(files, &command, &relative)?;
                winc_editor::shell::run_agent_command(
                    shell,
                    &files.root,
                    &cwd,
                    &command,
                    timeout,
                    cancel,
                    command_policy,
                    log,
                )
            })?;
            let text = format!(
                "{}{}{}\nexit {}",
                output.stdout,
                if output.stderr.is_empty() {
                    ""
                } else {
                    "\n[stderr]\n"
                },
                output.stderr,
                output.code.map_or_else(|| "?".into(), |n| n.to_string())
            );
            if output.code != Some(0) {
                return Err(text);
            }
            text
        }
        _ => return Err(format!("Unknown tool: {}", call.name)),
    };
    Ok(Some((guided(result, guidance), None)))
}

fn apply_edit(
    files: &mut Files,
    call: &ai::ToolCall,
    edit: Arc<Edit>,
    cancel: &Cancel,
    ask: &impl Fn(ApprovalRequest) -> Decision,
) -> Execution {
    if cancel.is_cancelled() {
        return Err("Cancelled".into());
    }
    let decision = ask(approval_request(call, Some(edit.clone())).expect("prepared edit"));
    if cancel.is_cancelled() && !matches!(decision, Decision::Buffer(..)) {
        return Err("Cancelled".into());
    }
    match decision {
        Decision::Allow | Decision::Buffer(..) => {}
        Decision::Error(e) => return Err(e),
        _ => return Ok(None),
    }

    let mut change = edit.change.clone();
    let text = if let Decision::Buffer(id, rev) = decision {
        files.buffers.insert(
            files.root.join(&edit.change.path),
            (id, rev, ropey::Rope::from_str(&edit.change.after)),
        );
        "Applied in the editor buffer. Changes are unsaved."
    } else {
        if let Some(disk) = files.commit_recorded(&edit, files.store.as_ref())? {
            change = disk.into_change();
        }
        "Saved to disk."
    };
    files.record_edit(&edit, matches!(decision, Decision::Allow))?;
    let note = files::diagnostics(&edit.change);
    Ok(Some((format!("{text}{note}"), Some(change))))
}

fn tool_guidance(files: &mut Files, args: &ToolArgs) -> Result<String, String> {
    Ok(match args.string("path") {
        Some(path) => files.new_guidance(&files::relative(&path)?),
        None => String::new(),
    })
}

fn guided(result: String, guidance: String) -> String {
    if guidance.is_empty() {
        result
    } else {
        truncate(&format!("{guidance}\n\n{result}"))
    }
}

/// 截断工具结果，避免把过多内容发送给模型。
fn truncate(text: &str) -> String {
    if text.len() <= FILE_LIMIT {
        return text.to_owned();
    }
    let marker = t!("agent-output-omitted");
    let space = FILE_LIMIT - marker.len() - 2;
    let mut end = space / 2;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    // A streaming buffer can already have this marker at its midpoint.
    if let Some(i) = text[..end].rfind('\n')
        && end - i <= 3
        && text[i + 1..].starts_with(marker)
    {
        end = i;
    }
    let mut tail = text.len() - (space - end);
    while !text.is_char_boundary(tail) {
        tail += 1;
    }
    format!("{}\n{marker}\n{}", &text[..end], &text[tail..])
}

pub(crate) fn exit_code(text: &str) -> Option<&str> {
    let value = text.trim_end().rsplit('\n').next()?.strip_prefix("exit ")?;
    (value == "?" || value.parse::<i32>().is_ok()).then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tool_blocks() {
        let (clean, calls) = parse_tools(
            "我先看一下文件。\n<tool>{\"name\":\"read_file\",\"path\":\"src/main.rs\"}</tool>\n",
        );
        assert_eq!(clean, "我先看一下文件。");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].name, "read_file");
        assert_eq!(
            calls[0].args.get("path").and_then(Json::as_str),
            Some("src/main.rs")
        );
    }

    #[test]
    fn rejects_parent_paths() {
        assert!(safe_path(Path::new("/project"), "../secret").is_err());
        assert!(safe_path(Path::new("/project"), "/etc/passwd").is_err());
        assert_eq!(
            files::relative("src/main.rs").unwrap(),
            PathBuf::from("src/main.rs")
        );
    }

    #[test]
    fn a_slash_command_activates_a_skill() {
        let skills = [crate::app::agent_skills::Skill {
            name: "review".into(),
            description: "审查改动".into(),
            body: "读代码".into(),
            tools: None,
        }];
        assert_eq!(
            skill_command(&skills, "/review 看一下这个函数"),
            ("看一下这个函数".to_owned(), Some(0))
        );
        // 只有技能名、没有内容时按普通问题发出，免得发出一条空消息。
        assert_eq!(
            skill_command(&skills, "/review"),
            ("/review".to_owned(), None)
        );
        // 未知技能或普通问题都不改当前选择。
        assert_eq!(
            skill_command(&skills, "/other 你好"),
            ("/other 你好".to_owned(), None)
        );
        assert_eq!(
            skill_command(&skills, "普通问题"),
            ("普通问题".to_owned(), None)
        );
    }

    #[test]
    fn only_writes_and_commands_need_approval() {
        let call = |name: &str, arguments: &str| ai::ToolCall {
            id: "c1".into(),
            name: name.into(),
            arguments: arguments.into(),
        };
        let dir = tempfile::tempdir().unwrap();
        let files = Files::open(dir.path(), Buffers::new()).unwrap();
        assert!(approval_request(&call("read_file", r#"{"path":"a.txt"}"#), None).is_none());
        let command = approval_request(
            &call("run_command", r#"{"command":"cargo test","cwd":"crates"}"#),
            None,
        )
        .unwrap();
        assert_eq!(command.tool, "run_command");
        assert_eq!(command.detail, "crates $ cargo test");
        assert!(command.diff.is_empty());
        let call = call("write_file", r#"{"path":"a.txt","content":"hello"}"#);
        let write = approval_request(&call, Some(files.prepare(&call).unwrap())).unwrap();
        assert_eq!(write.detail, "a.txt");
        assert_eq!(write.diff.len(), 1);
        assert_eq!(write.diff[0].kind, DiffKind::Added);
        assert_eq!(write.diff[0].text, "hello");
    }

    #[test]
    fn diff_preview_marks_changed_lines_and_caps_long_changes() {
        let lines = diff_lines("one\ntwo\nthree", "one\nTWO\nthree");
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].kind, DiffKind::Removed);
        assert_eq!(lines[0].text, "two");
        assert_eq!(lines[1].kind, DiffKind::Added);
        assert_eq!(lines[1].text, "TWO");
        let old = (1..=30)
            .map(|n| format!("old{n}"))
            .collect::<Vec<_>>()
            .join("\n");
        let new = (1..=30)
            .map(|n| format!("new{n}"))
            .collect::<Vec<_>>()
            .join("\n");
        let lines = diff_lines(&old, &new);
        assert!(lines.iter().any(|line| line.kind == DiffKind::More));
        assert!(lines.len() <= DIFF_LINES * 2 + 1);
    }

    #[test]
    fn context_estimate_and_tool_results_are_capped() {
        assert_eq!(estimate_tokens("abcd"), 1);
        assert_eq!(estimate_tokens("中文"), 2);
        let long = format!(
            "start\n{}\nerror: 编译失败\nexit 2",
            "文".repeat(FILE_LIMIT)
        );
        let saved = truncate(&long);
        assert!(saved.len() <= FILE_LIMIT && saved.contains(t!("agent-output-omitted")));
        assert!(saved.starts_with("start\n") && saved.ends_with("error: 编译失败\nexit 2"));
        let mut live = String::new();
        for _ in 0..60 {
            live.push_str(&"异".repeat(1111));
            live = truncate(&live);
        }
        assert_eq!(live.matches(t!("agent-output-omitted")).count(), 1);
    }
}

#[cfg(test)]
mod regression;
