//! One recovery opportunity for a bare announcement before any tool was run.
use super::*;

pub(in crate::app::agent) const RESUME: &str = "Continue the original task now. Use the available tools to make progress, or give the answer or a specific blocker. Do not repeat an announcement.";

pub(in crate::app::agent) const RECHECK: &str = "Before concluding, reconcile the latest tool receipts and any unfinished checklist items with the original user request. Correct outstanding work within scope, or give the exact blocker and what remains. Respect denials and any request to skip tests. Never mark a step done without evidence.";

#[derive(Default)]
pub(super) struct Checks {
    unchecked: bool,
    unresolved: BTreeSet<String>,
    reviewed: bool,
    blocked: bool,
}

impl Checks {
    pub(super) fn record(&mut self, call: &ai::ToolCall, status: ToolStatus) {
        self.blocked |= matches!(
            status,
            ToolStatus::Blocked | ToolStatus::Denied | ToolStatus::Uncertain
        );
        if call.name == "update_plan" && status == ToolStatus::Done {
            self.unchecked = ToolArgs::parse(call).string("plan").is_some_and(|text| {
                text.lines().any(|line| {
                    let line = line.trim_start();
                    ["- [ ]", "* [ ]", "+ [ ]", "[ ]"]
                        .iter()
                        .any(|s| line.starts_with(s))
                })
            });
        } else if edits::is_edit(call)
            && let Some(path) = ToolArgs::parse(call).string("path")
        {
            if status == ToolStatus::Done {
                self.unresolved.remove(&path);
            } else if status == ToolStatus::Failed {
                self.unresolved.insert(path);
            }
        }
    }

    pub(super) fn answered(&self, answer: &str) -> bool {
        !self.blocked
            && self.unresolved.is_empty()
            && Self::conclusive(&answer.trim().to_lowercase())
    }

    fn conclusive(text: &str) -> bool {
        !text.is_empty()
            && !(text.contains(['?', '？'])
                || [
                    "未完成",
                    "尚未",
                    "失败",
                    "无法",
                    "还需",
                    "待确认",
                    "取消",
                    "拒绝",
                    "跳过",
                    "blocked",
                    "remaining",
                    "failed",
                    "unable",
                    "denied",
                    "skipped",
                    "incomplete",
                ]
                .iter()
                .any(|word| text.contains(word)))
    }

    // A single opportunity to reconcile an explicit completion claim. Do not
    // disturb a question, a partial handoff or a report of a blocker.
    pub(super) fn needs_review(&mut self, answer: &str) -> bool {
        if self.reviewed || (!self.unchecked && self.unresolved.is_empty()) {
            return false;
        }
        let text = answer.trim().to_lowercase();
        if !Self::conclusive(&text) {
            return false;
        }
        self.reviewed = [
            "已完成",
            "全部完成",
            "均已完成",
            "已经完成",
            "修改完成",
            "修复完成",
            "已全部",
            "all done",
            "all steps complete",
            "task complete",
            "successfully completed",
        ]
        .iter()
        .any(|word| text.contains(word))
            || matches!(text.as_str(), "done" | "done." | "完成" | "完成。");
        self.reviewed
    }
}

pub(super) fn premature(history: &[ChatMessage]) -> bool {
    let Some((reply, history)) = history.split_last() else {
        return false;
    };
    let Some(request) = history.iter().rev().find(|m| !delegation::is_report(m)) else {
        return false;
    };
    if request.role != "user" || request.tool_call_id.is_some() || request.content == RESUME {
        return false;
    }
    let intent = request
        .content
        .split("\n\n")
        .next()
        .unwrap_or("")
        .trim()
        .to_lowercase();
    if intent.starts_with('/')
        || intent.contains(['?', '？'])
        || [
            "plan this task.",
            "explain",
            "what ",
            "why ",
            "how ",
            "只回复",
            "请回复",
            "解释",
            "为什么",
            "如何",
            "不要执行",
            "只要计划",
            "翻译",
        ]
        .iter()
        .any(|s| intent.starts_with(s))
    {
        return false;
    }
    let work = [
        "检查",
        "查看",
        "读取",
        "查找",
        "分析",
        "修改",
        "实现",
        "修复",
        "创建",
        "新增",
        "优化",
        "添加",
        "重构",
        "检测",
        "更新",
        "完成",
        "帮我",
        "inspect ",
        "check ",
        "read ",
        "implement ",
        "fix ",
        "add ",
        "update ",
        "create ",
        "change ",
        "refactor ",
    ];
    if !work.iter().any(|s| intent.contains(s)) {
        return false;
    }
    let text = reply
        .content
        .trim()
        .trim_end_matches(['。', '.', '…', '！', '!'])
        .to_lowercase();
    if text.is_empty()
        || text.chars().count() > 63
        || text.contains(['\n', '。', '!', '?', '？', '：', ':', '；', ';'])
        || [
            "无法",
            "不能",
            "需要你",
            "请提供",
            "但是",
            "已经",
            "完成了",
            "请先",
            "blocked",
            "cannot",
            "can't",
        ]
        .iter()
        .any(|s| text.contains(s))
    {
        return false;
    }
    let body = ["好的，", "好的, ", "好，"]
        .iter()
        .find_map(|s| text.strip_prefix(s))
        .unwrap_or(&text);
    [
        "准备开始",
        "我准备",
        "我先",
        "我会先",
        "我将",
        "我现在",
        "接下来我",
        "让我先",
        "i'll ",
        "i’ll ",
        "i will ",
        "let me ",
        "i'm going to ",
    ]
    .iter()
    .any(|s| body.starts_with(s))
        && [
            "开始",
            "检查",
            "查一下",
            "查看",
            "看一下",
            "看看",
            "读取",
            "分析",
            "定位",
            "实现",
            "修改",
            "创建",
            "处理",
            "修复",
            "运行",
            "搜索",
            "inspect",
            "check",
            "look",
            "read",
            "implement",
            "review",
            "start",
            "fix",
        ]
        .iter()
        .any(|s| body.contains(s))
}

#[test]
fn only_unambiguous_announcements_trigger_continuation() {
    let check = |user: &str, reply: &str| {
        premature(&[
            ChatMessage::new("user", user),
            ChatMessage::new("assistant", reply),
        ])
    };
    assert!(check("读取 sample.txt 最后一行", "准备开始检查。"));
    assert!(check(
        "Fix this regression",
        "I'll inspect the tests first."
    ));
    assert!(!check("只回复准备开始检查。", "准备开始检查。"));
    assert!(!check("如何修改它？", "我先检查。"));
    assert!(!check("你好\n\nAGENTS.md\n帮我修改代码", "我先检查。"));
    assert!(!check("修改界面", "我需要你提供截图。"));
    assert!(!check("修复", "我先检查。需要你选择版本。"));
}
