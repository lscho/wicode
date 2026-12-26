# WiCode 项目助手

WiCode 在本机管理会话、工具调用、审批和文件改动。模型由当前项目通道提供，支持 Chat Completions、Responses、Messages 和 Interactions。本轮验收使用 macOS 和回环服务。

## 日常工作

| 场景 | 入口与行为 |
| --- | --- |
| 配置模型 | 在「设置 → AI」打开或添加服务商。创建前可以读取模型目录或手动录入。展开所属模型可配置上下文窗口、思考能力与默认档位。思考能力支持强度、自适应、预算、级别和开关。窗口和档位分别按当前通道、完整模型 ID 和协议查询，显示手动设置、服务商返回、模型规格推断、旧版偏好或未识别。有效思考档位显示在模型详情中，默认选项沿用服务商设置。输入框只列出项目通道内的模型。[项目通道](../crates/winc-config/src/config/ai.rs) · [思考能力](../crates/winc-config/src/config/ai/thinking.rs) |
| 查看上下文 | 点击输入框的百分比查看项目服务商、模型、窗口大小、来源和用量。按当前通道和完整模型 ID 查找手动值与服务商目录，上限缺失时桌面端自动查询目录。已知模型可先按规格推断，服务商返回后以该通道的限制为准。未知模型使用 48k 默认输入预算。`/context 32768` 设置手动值，`/context auto` 清除覆盖。[解析优先级](../crates/winc-config/src/config/ai/context.rs) · [通道查询](../crates/winc-app/src/app/settings/ai/discovery.rs) · [弹窗](../crates/winc-app/src/view/agent/context.rs) |
| 管理对话 | 顶部的「+」可新建或打开历史。分栏可以并排查看代码和对话，或查看两个对话。各标签独立保留草稿和滚动位置，重开后恢复选中的标签。用 `/sessions 关键词` 搜索，用 `/fork` 分叉，也可点击旧提问的分支图标。[会话标签](../crates/winc-app/src/app/agent/tabs/tests.rs) · [分叉](../crates/winc-app/src/app/agent/branching/tests.rs) |
| 计划、技能与澄清 | `/plan 任务` 以只读方式检查项目。输入框键入 `/` 查找技能。运行途中可以补充要求、回答澄清问题或停止。[命令](../crates/winc-app/src/app/agent/commands.rs) · [澄清](../crates/winc-app/src/app/agent/questions/tests.rs) |
| 保存项目习惯 | `/memory add 内容` 记录约定，`/memory` 查看编号，`/memory forget 编号` 移除。记忆在项目内共享，桌面对话、CLI、子任务和审查均可读取。[项目记忆](../crates/winc-app/src/app/agent/memory.rs) |
| 运行本地钩子 | `/hooks before 命令` 和 `/hooks after 命令` 配置轮次前后的命令，`/hooks` 查看，`/hooks clear before` 或 `/hooks clear after` 清除。命令沿用审批和隔离。前置命令成功后将输出摘录传给模型，后置命令在该轮成功后运行。只读轮次跳过，续跑沿用原命令和已记录的回执。[钩子](../crates/winc-app/src/app/agent/hooks.rs) |
| 决定权限 | 输入框提供「请求批准」「帮我批准」「完全访问权限」。另有只读、工作区写入禁网和工作区写入联网预设。在 macOS 上，当前模型单独评审脚本和依赖下载。低风险脚本禁网运行。允许的公开依赖下载会重建命令，使用独立的联网沙盒、临时用户目录和禁用安装脚本的参数。执行前复核项目脚本、清单和下载目标。敏感、破坏性、超出沙盒和风险不明的操作需确认，评审不可用时不执行。同一用户指令中只记住拒绝，不复用批准。清理仅自动处理本轮通过文件工具新建、身份和内容均未变的单个预览文件。[本地规则](../crates/winc-app/src/app/agent/permissions/inspection.rs) · [模型评审](../crates/winc-app/src/app/agent/permissions/reviewer.rs) · [依赖下载](../crates/winc-app/src/app/agent/permissions/download.rs) · [执行前复核](../crates/winc-app/src/app/agent/permissions/evidence.rs) · [命令隔离](../crates/winc-editor/src/tools/shell/agent.rs) |
| 查看改动与撤回 | 文件编辑可预览，打开的文件通过编辑器缓冲区接收改动。`/diff turn` 查看最近一轮，`/undo turn` 可选择文件撤回。撤回前核对已保存的版本，并保留二进制内容、符号链接及权限。[快照](../crates/winc-app/src/app/agent/checkpoint/tests.rs) |
| 审查代码 | `/review` 可检查未提交修改、基准分支、提交或自定义范围。可按改动片段所处的版本读取其他受跟踪文件，引用关联行。重试复用已读取的片段。发现可以跳转源码或读保存的片段、标记已处理、备注、同范围复查和逐项复核。Git、单文件和整轮差异的行评论随下条消息发送。[审查结果](../crates/winc-app/src/app/agent/review/report.rs) · [差异评论](../crates/winc-app/src/app/agent/comments/tests.rs) |
| 定位符号 | `inspect_symbol` 读取大纲、定义和引用，优先使用打开文档的语言服务器。连接支持层级的语言服务器后，还可查调用方、被调用方、父类型和子类型。调用处和声明均可跳转。大纲、定义和引用的语法结果标为候选。[符号检查](../crates/winc-app/src/app/agent/symbols.rs) |
| 跟踪长任务 | 等待行按真实模型事件、工具状态和最近一次成功调用显示进度，每 10 秒更新本轮用时，不保存临时提示。单轮最多 256 次调用，同一操作连续失败三次后再重复时暂停，支持继续本轮。[进度](../crates/winc-app/src/app/agent/progress.rs) · [调用保护](../crates/winc-app/src/app/agent/job/limits.rs) |
| 调整等待时间 | 在「设置 → AI → 流式回复超时」设置 `ai.streamTimeout`，可选 10 至 600 秒。默认从发起请求起等待 120 秒，每次收到模型事件重新计时。SSE 注释和心跳不延长等待。建立连接最多等待 30 秒，单个流式请求最长 30 分钟。普通请求默认限时 30 秒。旧配置如只显式填写了 `ai.timeout`，流式请求保留该总时限，直到单独设置流式超时。[请求处理](../crates/winc-editor/src/tools/ai/stream.rs) |
| 恢复中断的一轮 | 连接失败或 HTTP 429 时自动重试一次。超时后由用户决定是否继续。重试遇到相同错误且中间没有其他输出时，沿用同一条中断提示。已中断的轮次可点「继续此轮」或用 `/retry`。重开后仍可复用已有工具结果。只有人工核对或明确确认未执行后，才处理缺少回执的操作。[续跑回归](../crates/winc-app/src/app/agent/recovery/tests.rs) |
| 推进目标 | `/goal` 管理目标、预算、暂停和继续。目标随桌面对话保存。达到预算或模型确认完成、受阻后会停止。[目标](../crates/winc-app/src/app/agent/goals/tests.rs) |
| 并行处理 | `/tasks` 跳回后台任务和待审批事项。`/subagents` 查看子任务，默认并行 4 个，可调为 1–8 个，每轮最多启动 8 个。在「设置 → AI → 服务商 → 子 Agent 模型」选择通道内的模型。探索、规划、实现、审查及自定义角色优先使用单独配置，其次是默认子模型，最后是聊天模型。展开运行卡片可补充要求。只读子任务可读取未保存的缓冲区，子任务用量计入父目标预算。[子任务](../crates/winc-app/src/app/agent/delegation/tests.rs) |
| 审阅子任务补丁 | 本地 Git 项目的桌面对话可派发可写子任务，获批后在独立工作树编辑文件并运行禁网命令。展开完成卡片可审阅、应用补丁。应用前核对工作树版本与目标文件，保留目标暂存区。[工作树隔离](../crates/winc-app/src/app/agent/delegation/workspace.rs) · [补丁审阅](../crates/winc-app/src/app/agent/worktree.rs) |
| 使用项目工具 | `/mcp` 浏览服务、工具、资源与 URI 模板。可在目录卡片填写模板参数，再读取生成的地址。`/mcp watch` 等待一次更新，`/mcp follow` 持续保存有变化的快照。连接失效时可重连，退出后可从历史卡片重新订阅。支持 stdio 和 Streamable HTTP、项目范围、逐次工具审批、OAuth、表单、图片和音频。[服务与订阅](../crates/winc-app/src/app/agent/mcp/tests.rs) · [资源](../crates/winc-app/src/app/agent/mcp/resources/tests.rs) |
| 检索网页并引用来源 | `/web 检索词` 可使用「设置 → AI → 网页检索工具」指定的 MCP 工具。审批通过后将来源交给当前通道的模型。回答附来源链接，检索步骤默认折叠，续跑会复用保存的结果。未配置工具时可使用兼容服务商的托管检索。[来源回归](../crates/winc-app/src/app/agent/web_search/tests.rs) |
| 隔离并交接文件 | `/worktree` 从工作区改动或选定版本创建独立对话。`/worktree new 分支 [版本]` 创建命名分支，沿用项目内的 `git.worktreeCopy` 清单。`/worktree diff` 审阅，`/worktree apply` 带回本地。`/handoff worktree` 和 `/handoff local` 在同一对话内往返。可归档工作树并在重开后恢复到原路径，保留分支、暂存区和文件。[交接回归](../crates/winc-app/src/app/agent/worktree/tests.rs) |
| 脚本调用与续跑 | `wicode --agent --cwd . --json` 输出结构化事件，默认只读。用 `--save` 保存命令行会话，`--sessions` 列出本项目会话，`--resume` 接着提问或恢复中断的一轮。重试沿用已完成的工具回执。已批准但结果不明的操作须先记录核对结果。长期目标也可跨进程查看、调预算和继续。[命令行入口](../crates/winc-app/src/app/agent/headless.rs) · [恢复回归](../crates/winc-app/src/app/agent/headless/journal/tests.rs) |

## 规划与协作

在「设置 → AI → 规划与协作」调整以下选项。桌面和 CLI 共用调度规则。复杂度由本地规则估计，建议在当前请求中明确写出步骤和模块。仅写“继续”时不会重新分析整段历史，重试也不会重复启动自动分工。

| 配置 | 默认值 | 用法 |
| --- | --- | --- |
| `ai.planning` | `auto` | `off` 关闭常规清单，`auto` 从多步骤任务开始列计划，`always` 每次列计划。显式 `/plan` 仍为只读。 |
| `ai.delegation` | `auto` | `off` 禁用，`manual` 在明确要求分工时由主模型派发，`auto` 为复杂任务安排协作，`eager` 也拆分中等任务。 |
| `ai.maxParallelAgents` | 4 | 范围 1–8。达到上限后排队。前置任务失败或取消时，依赖它的任务不启动。 |
| `ai.autoReviewChanges` | `true` | 自动协作的复杂任务有文件改动记录时，在最终答复前由审查角色检查一次。 |
| `ai.agentRetries` | 1 | 范围 0–3。只对连接失败或 HTTP 429 重试当前子模型请求，不重放已执行的编辑。 |

- 本次指令的动作、步骤、文件数量、范围、模块和验证要求用于判断复杂度。单文件只读和明确的简单修改保持轻量，跨文件或跨模块任务会提高等级。引用、围栏代码、附件和工具返回不参与判断。用户要求“不要使用子 Agent”时本轮禁用派发，项目或技能中的禁止指令始终生效。项目、技能和可用工具也会限制调度。[复杂度规则](../crates/winc-app/src/app/agent/delegation/intent.rs)
- 复杂任务先由探索与规划角色并行处理。关闭规划时跳过规划角色。多模块的大型开发任务在前置结果齐备后，由实现角色分模块并行准备精确修改建议。主模型接收有长度上限的报告，在现有权限内整合和修改。自动子任务只读，不会再次派发。主模型也可以用 `depends_on` 引用本轮已派发的子任务。[调度](../crates/winc-app/src/app/agent/delegation/schedule.rs)
- 计划与连续的子任务默认折叠，展开可查看任务、进度和各模型返回。失败和审批独立显示。模型调用 `update_plan` 时复用计划卡，后续勾选由模型维护。[进度](../crates/winc-app/src/app/agent/delegation/checklist.rs) · [回环测试](../crates/winc-app/src/app/agent/delegation/tests/automatic.rs)

## 多轮任务的处理与验证

1. **读取与执行**。按实际开放的工具生成提示。只给出开始预告时可追问一次。最多四次相邻且独立的读取并行执行，按原顺序回传。目录和搜索可分页，超长行可按 UTF-8 字节位置续读。服务商需要的思考续接数据只回传给原通道和模型。[执行循环](../crates/winc-app/src/app/agent/job.rs) · [分页](../crates/winc-app/src/app/agent/files/pages.rs)
2. **编辑与复核**。`edit_file` 可一次提交多处不重叠的精确替换。连续编辑不同文件时，最多 16 个文件成组预检，逐项审批并核对版本。拒绝或写入失败后停止该组余项，已应用的文件保留。工具返回 JSON 和合并冲突检查结果。`inspect_symbol` 的 `diagnostics` 操作可查询打开文档当前版本的语言服务器报告。计划仍有未勾选项或编辑失败却宣告完成时，助手可额外复核一次。[批量编辑](../crates/winc-app/src/app/agent/job/edits.rs) · [完成检查](../crates/winc-app/src/app/agent/job/completion.rs)
3. **图片与视觉检查**。将项目内外的图片拖入对话，或在输入框粘贴截图及复制的文件。每条消息最多 4 张，拖放与粘贴每张最多 8 MiB。草稿和发送记录保存图片快照，重开对话后可继续追问。压缩时预算允许会保留最近一组。服务商明确不支持图片时阻止提交，未知时允许尝试。「帮我批准」自动发送常规项目图片和 macOS 上本地网页的截图。自动预览使用临时 Chrome 配置、模拟钥匙串和[仅处理项目资源的本地代理](../crates/winc-app/src/app/agent/visual/local.rs)，支持本地模块。其他模式仍逐次确认，手动批准的网页可能联网。浏览器运行失败后，本轮不再启动它。命令行使用这些工具需要 `--interactive`。工具结果只记录文字，图片在该组结果之后发给模型。[图片输入](../crates/winc-app/src/app/agent/images/draft.rs) · [视觉检查](../crates/winc-app/src/app/agent/visual.rs)

回环测试用预设的模型响应验证多次请求之间的工具顺序、版本冲突、完成复核和图片授权范围。测试可以复现执行流程，无法衡量某个线上模型的编码能力。[多轮任务](../crates/winc-app/src/app/agent/job/tests.rs) · [草稿与追问](../crates/winc-app/src/app/agent/images/sent/tests.rs)

## 对话历史

- 编辑区和侧栏中的提问靠右，短消息气泡随内容收窄。回答和工具靠左。鼠标悬停或键盘聚焦时，在消息下方显示复制和分叉按钮。读屏仍可区分发言者。[消息布局回归](../crates/winc-app/src/app/snapshot/agent_panel/messages.rs)
- 成功的调用折为一行，可同时摘要读取、编辑、命令、网页检索和 MCP。展开分组再查看单次调用的参数与结果。自动批准时不额外显示评审提示。需要手动确认的调用保留审批卡。若 `ls` 已列出当前目录、随后用 `cat` 读取单个文件未成功，卡片显示「部分完成」和文件名。展开可查看原始输出和退出码。[工具摘要](../crates/winc-app/src/app/agent/activity/tests.rs)
- Markdown 支持详情、列表、引用、脚注和横向滚动的宽表格。代码围栏支持语法高亮、折叠、复制与打开全文。查找能展开包含命中的父级并定位代码或表格。[Markdown 交互](../crates/winc-app/src/app/snapshot/agent_panel/markdown.rs)
- 可跨消息拖选，macOS 可对选区查找释义及翻译。Tab、F6 和 Esc 可在输入框与历史之间移动。辅助功能可操作顶部标签、工具折叠、审批模式、模型和思考档位、技能菜单与 AI 设置，也可阅读编辑器和差异正文。[划词](../crates/winc-app/src/app/snapshot/agent_panel/selection.rs) · [辅助功能](../crates/winc-app/src/app/accessibility/tests.rs)
- 长回复和成功工具结果按需读取并校验。剪贴板及只读编辑器使用保存的全文，查找覆盖归档内容。旧格式会话可读，保存时会归档长正文。图片可查看发送时的版本，也可打开当前项目文件。[长正文](../crates/winc-app/src/app/agent/history/text.rs) · [图片](../crates/winc-app/src/app/agent/images/sent/tests.rs)
- 长日志回归分段送入输出，在浅色和深色侧栏搜索命中、复制、打开全文、重开及分叉。归档缺失时仍可查看预览。[命令日志](../crates/winc-app/src/app/agent/logs/tests.rs)

## 历史和文件快照开销

在 Apple Silicon macOS 的 release 构建上测量会话恢复与离屏渲染。数据为三次中位数，受文件缓存与机器负载影响。

| 场景 | 结果 | 测量范围 |
| --- | --- | --- |
| 从磁盘查找并打开会话 | 搜索 **32.1 ms**，选择结果 **79.1 ms** | 10,000 条可见消息和 10,000 条模型记录，包含长工具输出和图片数据。选择结果包括载入会话及建立本次会话内的搜索索引。共享内容有 834 块，共 2,295,185 字节，单份会话清单为 59,656 字节 |
| 从新进程恢复 10,000 条消息 | 按需读取后，项目及会话恢复从 **114.2 ms** 降至 **23.8 ms**，离屏首帧从 **129.8 ms** 降至 **38.1 ms**，峰值 RSS 从 **78.6 MiB** 降至 **55.2 MiB** | 两组各用三个独立进程打开同一份历史，包含 10,000 条可见消息及约 9.39 MiB 模型文本。基线在首帧前读取模型记录。两组首帧均排版 10 条，首次会话内查找约 20 ms。操作系统可能已缓存文件，测量使用离屏渲染 |
| 已载入长历史后第一次绘制 | **18.5 ms**，只排版 **10 条** | 单独的 10,000 条混合消息，计时从内存数据构造完毕开始，绘制 1280 × 820 逻辑像素的整窗 |
| 从新进程恢复 128 条长命令日志 | 项目及会话恢复从 **66.5 ms** 降至 **15.3 ms**，离屏首帧从 **91.5 ms** 降至 **33.9 ms**，峰值 RSS 从 **58.5 MiB** 降至 **51.1 MiB** | 33.34 MiB 命令输出，按原方式保存 64 KiB 摘录或使用新版归档。恢复时载入的可见历史文字从 8.00 MiB 降至 512.6 KiB，两组首帧都排版 20 条。重复度较高的完整输出在对象库占 299.2 KiB。[测量用例](../crates/winc-app/src/app/agent/logs/tests/timings.rs) |
| 从新进程恢复长回复和工具结果 | 项目及会话恢复从 **110.7 ms** 降至 **18.7 ms**，离屏首帧从 **136.6 ms** 降至 **34.4 ms**，峰值 RSS 从 **67.3 MiB** 降至 **53.0 MiB** | 320 条长回复与工具结果、48 条短回复和 12 张项目图片。启动时载入的历史文字从 13.1 MiB 降至 162.4 KiB。首次全文查找从 62.7 ms 增至 171.1 ms，桌面在后台读取归档正文。两组首帧均排版 20 条。[测量用例](../crates/winc-app/src/app/agent/sessions/body_timings.rs) |

桌面命令执行前把不超过 64 KiB 的文件按内容去重，以最大 512 KiB 的批次压缩。大文件流式暂存。执行后核对哈希，只归档变化的版本。[批次存储](../crates/winc-app/src/app/agent/checkpoint/pack.rs)

| 规模与内容 | 执行前准备 | 执行后检查与归档 | 每轮两阶段合计 | 临时内容大小 |
| --- | ---: | ---: | ---: | ---: |
| 100 个编号文件，改进前 | 20.9 ms | 14.2 ms | **35.2 ms** | 400 KiB |
| 100 个编号文件，改进后 | 9.0 ms | 15.9 ms | **27.6 ms** | 2.1 KiB |
| 10,000 个编号文件，改进前 | 2.20 s | 1.16 s | **3.32 s** | 39.1 MiB |
| 10,000 个编号文件，改进后 | 0.58 s | 0.53 s | **1.10 s** | 211 KiB |
| 10,000 个伪随机文件，改进后 | 0.73 s | 0.53 s | **1.27 s** | 39.1 MiB |

合计取三次成对计时的中位数。临时内容按文件长度统计，操作系统缓存和块分配会影响实际磁盘 I/O。每次计时后都执行撤回并逐字节核对。独立回归覆盖跨批次文件、重复内容、大文件及刻意保留原修改时间的等长改动。[计时与撤回回归](../crates/winc-app/src/app/agent/checkpoint/tests.rs)

## 上游同步

Agent 开发分支为 `main`。WiCode 保留 Winc 的 Git 历史，通过合并 `upstream/dev` 接收更新。[同步命令](../README.zh-CN.md#同步-winc-上游)

本轮发布前已核对上游最新提交 `6dc07308ef55905d4193e691301fa8e791aa0e20`。由于上游同时包含大范围编辑器重构，直接覆盖会破坏已经验收的 Agent、配置隔离和 WiCode 品牌入口，因此使用保留 WiCode 内容的合并提交记录上游父提交，再按模块审阅兼容改动。后续同步仍需逐项验证，不能把合并历史本身当成所有上游行为已经移植。

## macOS 验收结果

- `main` 的规划与协作改动通过全工作区测试，含文档测试共 **1,468 项通过、0 项失败、35 项默认忽略**。桌面调试构建、格式检查和全目标 Clippy 通过。五个本地模拟模型覆盖并行启动、按依赖分工、实际写入临时项目、独立读回审查以及计划和协作卡折叠。另测前置失败、停止和重开。编译后的 CLI 通过 12 种调度场景，含并行数为 1、关闭调度、本轮禁止派发和项目限制。测试未使用真实服务商账户。[协作回归](../crates/winc-app/src/app/agent/delegation/tests/automatic.rs) · [设置持久化](../crates/winc-app/src/app/snapshot/agent_panel.rs)
- WiCode `0.0.8` 已记录 Winc `dev` 的最新提交 [`6dc07308ef`](https://github.com/DEEIX-AI/Winc/commit/6dc07308ef55905d4193e691301fa8e791aa0e20)。插件兼容版本和上游模块改动会在逐项审阅后更新。项目搜索可跟随目录符号链接，Agent 列举文件、搜索符号和采集撤回快照时会跳过链接。完整测试、Clippy、格式和发布脚本验证以本次发布日志为准。[发布流程](macos-release.zh-CN.md)
- 图片、角色派发、文件编辑、视觉工具及配置切换共 23 项专项测试通过，含默认忽略的 Chrome 实际渲染测试。离屏界面覆盖顶部标签和 330 像素侧栏。剪贴板使用应用内测试替身。测试移除原文件、重开、追问和编辑历史消息，核对发送字节及删除按钮。四种协议均检查请求结构，Chat Completions 和 Responses 另做回环发送测试。
- 编译后的命令行客户端连接本机模拟服务，同时派发探索和审查。两个不同模型的请求都抵达后服务才返回，主模型收到两份结果。另一轮依次拒绝和允许页面预览，模型仅收到获批页面的 640 × 400 截图，命令行输出未包含图片编码。以上均未使用真实账户。
- macOS arm64 发布构建使用 `io.github.lscho.wicode`、`wicode://` 和独立的终端辅助进程。验证了应用和项目图标、访达服务、临时签名及 DMG 完整性。只读挂载镜像后，主程序和辅助进程与打包前逐字节一致。本地包未做 Apple 公证，未启用自动更新。[macOS 打包](../xtask/src/dmg.rs)
- 在同一个临时用户目录交替启动 Winc 0.3.601 与 WiCode 0.2.719，分别校验两边的配置读取。WiCode 首次启动不导入原版设置、最近记录及项目记忆，CLI 写入记忆后原版文件逐字节不变。钥匙串回归使用进程内存储，验证旧 AI 密钥不会被读取，原版条目保持原样。[用户目录回归](../crates/winc/tests/macos_profile.rs) · [凭据隔离](../crates/winc-app/src/credentials/tests.rs)
- 同一目录下的项目配置和运行命令使用 `.wicode/`。打开旧项目会保留会话归属，增删目录不会回写 `.winc-project`。[项目文件回归](../crates/winc-app/src/app/snapshot/workspace/project.rs) · [运行配置回归](../crates/winc-app/src/app/snapshot/terminal/run.rs)
- 独立设置窗口使用打开它的项目路径。切换项目后，服务商和模型能力随绑定更新，修改项目通道不影响全局默认值。回归还覆盖服务商草稿、密钥遮盖、手动覆盖、过期目录响应和缺失能力的补查。鼠标和触控板可滚动覆盖 Agent 标签的设置弹窗。[服务商回归](../crates/winc-app/src/app/snapshot/settings/network.rs) · [能力识别](../crates/winc-app/src/app/settings/ai/discovery.rs) · [弹窗滚动](../crates/winc-app/src/app/snapshot/settings.rs)
- 回环模型依次发出 16 次成功调用、1 次失败调用、15 次成功调用和 3 次成功调用。跨过原来的 32 次限制后仍可收到最终回答。另测了 257 次调用整批暂停、同一失败操作三次后拦住第四次尝试，以及两种情况下重开会话并继续。CLI 遇到 257 次调用时未执行任何操作，用新进程和同一会话 ID 成功接续。[调用保护回归](../crates/winc-app/src/app/agent/permissions/tests.rs)
- 同一组项目图片、本地 HTML 截图、Python 脚本和名为 `secret.png` 的图片，在「请求批准」模式下询问 4 次。「帮我批准」只询问了敏感文件，拒绝后模型仅收到普通图片和网页截图。
- 交互式 CLI 与回环模型执行 12 个工具调用。只有递归删除、模型判为高风险的脚本和依赖安装要求确认。重复删除请求不再询问。当前模型收到项目 PNG 和 Chrome 渲染的 640×400 截图，低风险脚本和空依赖安装直接完成。另用临时项目验证 curl 获取 Three.js、npm 和 pnpm 安装指定版本的 is-number、pip 下载 six 的 wheel，以及 curl 查询公开依赖的 HTTP 状态码，五项均未弹出确认，也未运行项目的安装钩子。评审结果来自测试服务，实际提示次数取决于项目、命令和所选模型。[模型评审测试](../crates/winc-app/src/app/agent/permissions/reviewer/tests.rs) · [下载边界测试](../crates/winc-app/src/app/agent/permissions/download/tests.rs)
- 上一版使用独立配置启动 CLI，两个服务商分别给同名模型配置不同档位。六次请求都使用项目指定的通道和 `high` 档位。35 次调用包括 33 次文件读取、1 次自动批准的只读环境检查、1 次需要用户确认的 Python 脚本。拒绝脚本后任务仍能继续。进度行另测了工具折叠、流式回复、减弱动态效果和滚动位置保持。[等待状态回归](../crates/winc-app/src/app/snapshot/agent_panel/waiting.rs)
- 同名模型在两个项目通道的窗口分别按[模型规格](https://api-docs.deepseek.com/zh-cn/quick_start/pricing/)推断为 1M 和由模拟服务商返回 128k。会话使用 29,100 token 时，顶部标签和 330 像素侧栏分别显示 3% 和 23%。读屏回归检查了服务商、来源、手动覆盖与未知窗口。回环测试还验证了异步结果不会覆盖其他模型或新凭据。使用打包后的 CLI 发送约 6 万 token 的输入，1M 和手动指定的 100k 通道允许发送，32,768 的通道和未知模型的 48k 输入预算在发送前拦截。[弹窗回归](../crates/winc-app/src/app/snapshot/agent_panel/messages.rs) · [读屏回归](../crates/winc-app/src/app/accessibility/tests.rs) · [请求预算](../crates/winc-app/src/app/agent/compaction/tests.rs)
- 命令隔离测试检查了项目内写入、子目录运行、项目外写入拦截、`.git`、`.agents`、`.winc` 和 `.wicode` 目录写保护、联网开关、完全访问和取消。另实测了命令执行后的撤回、断线后重用既有结果，以及本地与工作树间的交接。[命令隔离测试](../crates/winc-editor/src/tools/shell/agent.rs) · [撤回](../crates/winc-app/src/app/agent/checkpoint/tests.rs) · [续跑](../crates/winc-app/src/app/agent/recovery/tests.rs)
- 回环服务在读取文件完成后先返回 72 字节 SSE 注释，第 32 秒返回正文。旧版在约 30 秒时中断，新版应用包在 32.04 秒时成功完成。连续两次超时后跨进程继续，用的是最初保存的读取结果，仅保留一条中断提示。另验证了持续输出、静默、心跳、取消和旧配置的显式总时限。[流式回归](../crates/winc-editor/src/tools/ai/tests.rs) · [超时设置](../crates/winc-app/src/app/settings/stepper.rs)
- 用隔离配置和回环模型运行最终 CLI，核对首次连接拒绝后的重试、一次项目文件读取和最终回答。桌面专项检查了顶部会话标签、分栏、默认工具折叠、浅色与深色代码显示、划词复制和归档全文检索。[顶部标签](../crates/winc-app/src/app/agent/tabs/tests.rs) · [长正文回归](../crates/winc-app/src/app/agent/history/text/tests.rs)
- 用独立进程和伪终端实测了会话接续、项目隔离和并发写入互斥。模型在命令完成后断线，重试时再次请求同一命令，标记文件仍只有一行。另在已批准的命令运行途中终止 CLI，重开后先核对结果，再复用回执。四种模型协议都通过回环服务验证了跨进程保留目标、前一轮回复和已用预算。[CLI 会话回归](../crates/winc-app/src/app/agent/headless/journal/tests.rs)
- 回环模型通过 Apple clangd 21.0.0 检查未保存的 C++ 缓冲区，验证了双向调用层级、父子类型以及含 emoji 的调用行列号。[语言服务器验收](../crates/winc-app/src/app/agent/symbols/tests.rs)
- 桌面与独立命令行进程都验证了跨文件审查续跑。暂存区与工作区版本不同时，结论记录所选暂存版本的片段，点击会打开原行或只读副本。[跨文件审查](../crates/winc-app/src/app/agent/review/tests.rs)
- 本地服务验证了模板参数、Unicode 与保留字符编码、订阅断线重连、快照去重和取消订阅。[模板](../crates/winc-app/src/app/agent/mcp/resources/tests.rs) · [订阅](../crates/winc-app/src/app/agent/mcp/tests.rs)
- 项目记忆通过多个桌面对话和独立 CLI 进程验证编号稳定及项目隔离。回环模型与 CLI 验证了拒绝钩子、只读跳过，以及断线后沿用原计划并复用已完成命令。普通对话和长期目标都实测了在后置命令执行中退出，重开后可核对结果并保留已生成的回答。[项目记忆回归](../crates/winc-app/src/app/agent/memory.rs) · [命令回执](../crates/winc-app/src/app/agent/headless/journal/tests.rs)
- 四种模型协议通过本地 MCP 和回环模型验证了同一来源格式。断线后复用已批准的检索，桌面重开后保留折叠状态及来源链接。[检索回归](../crates/winc-app/src/app/agent/web_search/tests.rs)
- 回环模型在真实 Git 工作树内完成写入和本地命令。验收涵盖拒绝派发、拦截扩大权限、跨重开审阅、过期补丁、冲突和保留暂存区。[可写子任务回归](../crates/winc-app/src/app/agent/delegation/tests.rs)
- 辅助功能回归覆盖模型通道选择、检索工具配置、审批模式、代码与差异阅读，并核对旧控件无法操作已切换的对话或审批。原生 AppKit 验收窗口通过系统辅助功能接口切换了通道、填写检索配置、展开工具卡并读取补丁和 Unicode 选区。VoiceOver 的实际语音播报仍待验收。[读屏回归](../crates/winc-app/src/app/accessibility/tests.rs)
