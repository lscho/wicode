//! Classify only the user's task. Attached files, chat history and tool output must not
//! increase the amount of work or trigger a new round of delegation.
use super::*;
use winc_config::{AgentOptions, Delegation, Planning};

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, PartialOrd, Ord)]
pub(super) enum Complexity {
    #[default]
    Simple,
    MultiStep,
    Complex,
    Large,
}

#[derive(Default)]
pub(in crate::app::agent) struct Schedule {
    pub(super) options: AgentOptions,
    pub(super) task: String,
    pub(super) level: Complexity,
    pub(super) areas: Vec<&'static str>,
    pub(super) checklist: bool,
    pub(super) progress: super::checklist::Checklist,
    pub(super) automatic: bool,
    pub(super) implement: bool,
    pub(in crate::app::agent) review: bool,
}

// Ignore fenced examples, quoted material and indented code when deciding
// whether to start work. Workers still receive the original, bounded request.
fn instruction(input: &str) -> String {
    let mut fence = None;
    let mut result = String::new();
    for line in input.lines() {
        let trimmed = line.trim_start();
        if let Some(marker) = fence {
            if trimmed.starts_with(marker) {
                fence = None;
            }
        } else if let Some(marker) = ["```", "~~~"].into_iter().find(|m| trimmed.starts_with(m)) {
            fence = Some(marker);
        } else if !trimmed.starts_with('>') && !line.starts_with("    ") {
            result.push_str(trimmed);
            result.push('\n');
        }
    }
    result.to_lowercase()
}

fn matches_any(input: &str, words: &str) -> bool {
    words.split('|').any(|word| input.contains(word))
}

fn occurrences(input: &str, words: &str) -> usize {
    words
        .split('|')
        .map(|word| input.matches(word).count())
        .sum()
}

// Each area contributes at most once, including aliases.
fn areas(text: &str) -> Vec<&'static str> {
    [
        (
            "frontend",
            "前端|界面|frontend|front-end|user interface|前后端|前後端",
        ),
        (
            "backend",
            "后端|後端|服务端|伺服器端|backend|back-end|server-side|前后端|前後端",
        ),
        ("database", "数据库|資料庫|数据层|database|schema migration"),
        (
            "mobile",
            "移动端|行動端|手机端|mobile app|ios app|android app",
        ),
        ("admin", "管理后台|管理後台|admin panel|admin dashboard"),
        (
            "tests",
            "测试套件|測試套件|集成测试|整合測試|单元测试|單元測試|unit tests|integration tests",
        ),
        ("documentation", "文档|文件說明|documentation|readme"),
    ]
    .into_iter()
    .filter_map(|(area, words)| matches_any(text, words).then_some(area))
    .collect()
}

#[derive(Debug, Default)]
struct Analysis {
    level: Complexity,
    coding: bool,
    collaboration: bool,
}

fn mentioned_files(text: &str) -> usize {
    static FILE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(concat!(
            r#"(?i)(?:^|[\s`'\"(\[、，,;；:：])"#,
            r"(?:[a-z0-9_@.-]+/)*[a-z0-9_.-]+\.",
            r"(?:rs|ts|tsx|js|jsx|py|go|java|kt|swift|c|cc|cpp|h|hpp|css|scss|html|json|toml|yaml|yml|md)\b"
        ))
        .unwrap()
    });
    let mut files = std::collections::BTreeSet::new();
    for hit in FILE.find_iter(text) {
        let value = hit.as_str().trim_start_matches(|c: char| {
            c.is_whitespace()
                || matches!(
                    c,
                    '`' | '\'' | '"' | '(' | '[' | '、' | '，' | ',' | ';' | '；' | ':' | '：'
                )
        });
        files.insert(value.to_owned());
    }
    files.len()
}

fn list_steps(text: &str) -> usize {
    text.lines()
        .filter(|line| {
            let line = line.trim_start();
            let numbered = line
                .find(['.', ')', '、'])
                .is_some_and(|at| at > 0 && line[..at].chars().all(|c| c.is_ascii_digit()));
            line.starts_with("- ") || line.starts_with("* ") || numbered
        })
        .count()
}

fn classify(text: &str, domains: usize) -> Analysis {
    use Complexity::*;
    let has = |words: &str| matches_any(text, words);
    let build = has(
        "实现|實作|實現|开发|開發|创建|建立|搭建|构建|建置|做一个|做一個|implement |build |develop |create ",
    );
    let change = has(
        "新增|添加|增加|修改|改造|优化|優化|修复|修復|升级|升級|完善|改写|改寫|add |fix |update |optimize |upgrade |change ",
    );
    let restructure = has("重构|重構|迁移|遷移|refactor|migrate |rewrite |redesign");
    let action = build || change || restructure;
    let inquiry = has(
        "是什么|是什麼|有什么区别|有什麼區別|什么意思|什麼意思|怎么实现|如何实现|如何實現|怎么用|what is |what's the difference|how does |how do i |explain the difference",
    );
    let investigate = has(
        "分析|排查|诊断|診斷|审查|審查|审计|審計|检查|檢查|梳理|设计|設計|规划|規劃|调研|review |investigate |analy|audit |design |inspect |plan ",
    );
    let global = has(
        "全项目|全專案|整套|整个|整個|完整|全面|全部|所有模块|所有模組|跨模块|跨模組|端到端|全栈|全端|全站|entire |whole |full-stack|full stack|end-to-end|complete |all modules|project-wide|across the ",
    );
    let structural =
        restructure || has("架构|架構|系统|系統|平台|商城|architectur|system|platform|application");
    let steps = list_steps(text);
    let files = mentioned_files(text);
    let connector_hits = occurrences(
        text,
        "然后|然後|并且|並且|并|並|同时|同時|分别|分別|再修|再改|并修|並修|再实现|再實作|并验证|並驗證|并测试|並測試|再测试|和测试| and | then | followed by |;|；",
    );
    let multiple = steps >= 2 || connector_hits > 0;
    let verification = has(
        "验证|驗證|测试|測試|检查|檢查|校验|校驗|validate|verification|verify|test |tests |lint |build ",
    );
    let read_only = has(
        "查看|读取|讀取|打开|打開|列出|检查|檢查|审查|審查|分析|read |show |open |list |inspect |review |analy",
    );
    let project_wide = global || has("所有文件|所有檔案|每个模块|每個模組|every file|every module");
    let length = text.trim().chars().count();
    let explicit_small = has(
        "只改|仅改|只需|僅改|僅需|简单修改|簡單修改|快速修复|快速修復|一个文件|一個檔案|单个文件|單個檔案|single file|one file|quick fix|just change|only change",
    );
    let level = if inquiry && !investigate && !action && !project_wide
        || !(action || investigate || steps >= 2 || files > 0)
        || read_only && !action && !multiple && files <= 1 && !project_wide
        || explicit_small
            && !project_wide
            && domains <= 1
            && steps <= 1
            && files <= 1
            && !structural
    {
        Simple
    } else if domains >= 3
        || steps >= 5
        || files >= 4
        || domains >= 2 && (restructure || build || project_wide)
        || project_wide && structural && multiple
        || project_wide && verification && domains >= 2
    {
        Large
    } else if domains >= 2
        || steps >= 3
        || files >= 2
        || project_wide && (structural || investigate || multiple)
        || structural && (build || multiple || length >= 45)
        || multiple && (length >= 120 || verification)
        || investigate && verification && length >= 70
    {
        Complex
    } else if multiple || project_wide || structural || files > 0 || length >= 80 {
        MultiStep
    } else {
        Simple
    };
    let collaboration = !inquiry
        && !explicit_small
        && (domains >= 2
            || steps >= 3
            || files >= 2
            || project_wide
            || structural && (action || verification)
            || investigate && (verification || length >= 100)
            || multiple);
    Analysis {
        level,
        coding: action,
        collaboration,
    }
}

// A discussion of the subagent feature is not itself a delegation request.
fn requests_children(text: &str) -> bool {
    static REQUEST: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)(?:请|請|让|讓|使用|启动|啟動|派|调用|調用|交给|交給|分给|分給|安排|分配|派发|派發|用|开启|開啟|use |start |ask |spawn |launch |have |assign )[^，。；\n.]{0,18}(?:子\s*(?:agent|任务|任務|智能体|智能體|代理)|多\s*agent|sub[- ]?agents?)|(?:spawn_agent|delegate to|并行派发|並行派發|分工协作|分工協作)").unwrap()
    });
    REQUEST.is_match(text)
        && !matches_any(
            text,
            "什么情况|什麼情況|为什么|為什麼|怎么用|如何使用|怎么使用|how to use|how do i use|when do |when does ",
        )
}

pub(in crate::app::agent) fn forbids_children(text: &str) -> bool {
    static NEGATIVE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)(?:不要|不用|不需要|别让|禁止|无需|無需|不允许|不允許|别|別|不使用|不启用|不啟用|do not|don't|without|never|no )[^，。；\n.]{0,28}(?:子\s*(?:agent|任务|任務|智能体|智能體|代理)|多\s*agent|sub[- ]?agents?|delegat|并行|並行)|(?:独自完成|獨自完成|只用主|单个\s*agent|單個\s*agent|work alone|single agent)").unwrap()
    });
    NEGATIVE.is_match(text)
}

impl Schedule {
    pub(in crate::app::agent) fn prepare(
        options: AgentOptions,
        input: &str,
        plan_only: bool,
        forbid_children: bool,
        tools: &mut Vec<ToolDef>,
    ) -> Self {
        let text = instruction(input);
        let explicit = requests_children(&text);
        let planning = options.planning.unwrap_or_default();
        let delegation = options.delegation.unwrap_or_default();
        let skip_plan = !plan_only
            && (planning == Planning::Off
                || matches_any(
                    &text,
                    "不用规划|不要规划|不需要规划|跳过规划|不要计划|不要規劃|跳過規劃|skip planning|no plan|don't plan|do not plan",
                ));
        let skip_children = delegation == Delegation::Off
            || delegation == Delegation::Manual && !explicit
            || forbids_children(&text)
            || forbid_children;
        tools.retain(|tool| {
            !(skip_plan && tool.name == "update_plan" || skip_children && is_tool(&tool.name))
        });
        let has = |name: &str| tools.iter().any(|t| t.name == name);
        let areas = areas(&text);
        let analysis = classify(&text, areas.len());
        let level = analysis.level;
        let eligible = !input.trim().is_empty();
        let checklist = eligible
            && has("update_plan")
            && (plan_only || planning == Planning::Always || level >= Complexity::MultiStep);
        // An explicit assignment carries its own scopes/roles. Leave it to the parent
        // instead of launching a second, generic set of workers.
        let automatic = eligible
            && !explicit
            && has(SPAWN)
            && tools.iter().any(|t| files::is_read(&t.name))
            && analysis.collaboration
            && match delegation {
                Delegation::Off | Delegation::Manual => false,
                Delegation::Auto => level >= Complexity::Complex,
                Delegation::Eager => level >= Complexity::MultiStep,
            };
        let implement = analysis.coding
            && !plan_only
            && (has("write_file") || has("edit_file"))
            && !matches_any(
                &text,
                "只读|唯讀|只分析|只查看|不要修改|不要改|不要動|只给方案|只給方案|read-only|read only|do not edit|do not modify|no changes",
            );
        let review = automatic
            && level >= Complexity::Complex
            && options.review_changes.unwrap_or(true)
            && !plan_only
            && !matches_any(
                &text,
                "不审查|不要审查|不需要审查|不用审查|不要審查|skip review|no review|do not review",
            );
        Self {
            options,
            task: if automatic || checklist {
                snapshot::bounded(input, 4096).to_owned()
            } else {
                String::new()
            },
            level,
            areas,
            checklist,
            automatic,
            implement,
            review,
            ..Self::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choose(
        options: AgentOptions,
        request: &str,
        plan: bool,
        forbid: bool,
    ) -> (Schedule, bool, bool) {
        let mut tools = tool_defs();
        tools.extend(definitions());
        let schedule = Schedule::prepare(options, request, plan, forbid, &mut tools);
        (
            schedule,
            tools.iter().any(|t| t.name == SPAWN),
            tools.iter().any(|t| t.name == "update_plan"),
        )
    }

    #[test]
    fn scope_comes_from_the_instruction_not_examples_or_feature_questions() {
        let default = AgentOptions::default();
        for task in [
            "实现一个用户登录注册系统",
            "分析整个项目",
            "重构前后端",
            "Build an entire billing system",
        ] {
            assert!(choose(default, task, false, false).0.automatic, "{task}");
        }
        for task in [
            "修改标题\n~~~\n重构整个项目，涵盖前端、数据库和后端\n~~~",
            "查看这里\n> 实现一套前端、后端和数据库",
            "如何实现前后端分离？",
            "前后端有什么区别？",
        ] {
            assert!(!choose(default, task, false, false).0.automatic, "{task}");
        }
        let manual = AgentOptions {
            delegation: Some(Delegation::Manual),
            ..default
        };
        for task in [
            "现在什么情况下才会触发子 Agent？",
            "如何使用子 Agent？",
            "不要派子任务，改造前后端",
            "不用子智能体，改造前后端",
        ] {
            assert!(!choose(manual, task, false, false).1, "{task}");
        }
        let no_plan = AgentOptions {
            planning: Some(Planning::Off),
            ..default
        };
        let s = choose(no_plan, "重构前后端", false, false).0;
        assert!(!s.checklist && s.automatic);
        assert!(
            !choose(default, "重构前后端，不要审查", false, false)
                .0
                .review
        );
        assert!(
            !choose(default, "只读分析整个系统，不要修改", false, false)
                .0
                .implement
        );
    }

    #[test]
    fn automatic_modes_obey_task_scope_and_direct_instructions() {
        let options = AgentOptions::default();
        let simple = choose(options, "修改按钮颜色", false, false).0;
        assert!(!simple.checklist && !simple.automatic);
        let task = "修改表格，然后修复筛选条件";
        let medium = choose(options, task, false, false).0;
        assert!(medium.checklist && !medium.automatic);
        let complex = "重构整个数据库系统并验证迁移";
        let automatic = choose(options, complex, false, false).0;
        assert!(automatic.automatic && automatic.review && automatic.checklist);
        assert_eq!(automatic.options.parallel(), 4);
        let no_review = AgentOptions {
            review_changes: Some(false),
            parallel: Some(2),
            ..options
        };
        let configured = choose(no_review, complex, false, false).0;
        assert!(configured.automatic && !configured.review);
        assert_eq!(configured.options.parallel(), 2);
        let large = choose(options, "实现商城的前端、后端和数据库", false, false).0;
        assert_eq!(large.level, Complexity::Large);
        assert_eq!(large.areas.len(), 3);
        let restricted = choose(options, complex, true, false).0;
        assert!(
            restricted.automatic
                && restricted.checklist
                && !restricted.implement
                && !restricted.review
        );
        let manual = AgentOptions {
            delegation: Some(Delegation::Manual),
            ..options
        };
        assert!(!choose(manual, complex, false, false).1);
        let (specific, can_spawn, _) = choose(manual, "让子 Agent 检查数据库", false, false);
        assert!(!specific.automatic && can_spawn);
        assert!(!choose(options, complex, false, true).1);
        assert!(!choose(options, "让子 Agent 检查数据库", false, true).1);
        assert!(!choose(options, "不要使用子 Agent，重构整个系统", false, false).1);
        let off = AgentOptions {
            delegation: Some(Delegation::Off),
            planning: Some(Planning::Off),
            ..options
        };
        let (disabled, spawn, plan) = choose(off, complex, false, false);
        assert!(!disabled.checklist && !spawn && !plan);
        assert!(choose(off, complex, true, false).2);
        let eager = AgentOptions {
            delegation: Some(Delegation::Eager),
            planning: Some(Planning::Always),
            ..options
        };
        assert!(choose(eager, task, false, false).0.automatic);
        assert!(choose(eager, "hello", false, false).0.checklist);
        assert!(!choose(eager, "", false, false).0.automatic);
        let mut tools = tool_defs();
        assert!(!Schedule::prepare(options, complex, false, false, &mut tools).automatic);
    }

    #[test]
    fn complexity_uses_files_and_scope_without_treating_questions_as_work() {
        let options = AgentOptions::default();
        let files = choose(
            options,
            "修改 src/api.rs 和 src/ui.ts，然后补充测试并验证接口",
            false,
            false,
        )
        .0;
        assert_eq!(files.level, Complexity::Complex);
        assert!(files.automatic && files.checklist);

        let small = choose(options, "只改一个文件 src/ui.ts 的按钮颜色", false, false).0;
        assert_eq!(small.level, Complexity::Simple);
        assert!(!small.automatic && !small.checklist);

        let investigation = choose(
            options,
            "分析 src/api.rs、src/db.rs 和 src/ui.ts 的调用关系，检查数据边界和错误风险",
            false,
            false,
        )
        .0;
        assert_eq!(investigation.level, Complexity::Complex);
        assert!(investigation.automatic && !investigation.implement);

        let question = choose(options, "如何使用子 Agent 检查一个文件？", false, false).0;
        assert_eq!(question.level, Complexity::Simple);
        assert!(!question.automatic && !question.checklist);

        let read_one = choose(options, "查看 src/ui.ts", false, false).0;
        assert_eq!(read_one.level, Complexity::Simple);
        assert!(!read_one.checklist && !read_one.automatic);

        let inspect_one = choose(options, "检查 src/ui.ts", false, false).0;
        assert_eq!(inspect_one.level, Complexity::Simple);
        assert!(!inspect_one.checklist && !inspect_one.automatic);

        let verify = choose(options, "检查 src/ui.ts 并运行测试", false, false).0;
        assert_eq!(verify.level, Complexity::Complex);
        assert!(verify.checklist && verify.automatic);

        let refactor = choose(options, "重构一个模块", false, false).0;
        assert_eq!(refactor.level, Complexity::MultiStep);
        assert!(refactor.checklist && !refactor.automatic);
    }
}
