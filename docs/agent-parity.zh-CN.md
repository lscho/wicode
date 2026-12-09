# Winc Agent 与 Codex 能力对标

2026 年 12 月 9 日，基于 Winc 的 `dev` 工作区。对话和文件可在顶部标签间切换，输入框下可选择三种审批模式。Winc 能读取未保存的代码、查询定义和引用、执行获准的改动、运行命令、查看差异并撤回。模型断线后可以沿用已保存的工具结果，同一对话可以在本地和关联工作树之间往返。两种引擎都可跨轮推进长期目标并在重开后继续，也可从父会话查看子任务和逐项审阅代码发现。内置引擎可并行派发只读子任务，通过浏览器授权连接 MCP 服务，浏览资源、订阅下一次更新并附上文本快照。MCP 工具和资源请求可在侧栏填写表单并确认浏览器操作。历史卡片能预览工具返回的图片，并打开保存的音频。在 Git、单文件和整轮差异中添加的行评论会随下一条消息交给当前引擎。对话正文与代码支持划词，标签、可见历史和审批控件已接入辅助功能接口。剩余差距主要在长历史按需加载、子任务配置、持续资源监控，以及跨平台验收。

本地 Agent 是本次对标的范围。定时任务、云任务、真实账户和 SSH 已排除。

Winc 有两条执行路径。在设置中选择模型供应商后，**内置引擎**负责构建上下文、调用工具、审批和保存结果，本地 shell 借用 Codex 的系统沙箱。选择 **Codex 对话** 后，已安装的官方 CLI 通过 app-server 管理模型、原生线程和工具，Winc 负责编辑器界面、审批与历史记录。两者都有 `/review`。内置对话将限定范围的代码差异交给当前供应商，Codex 对话调用官方 `review/start`。[内置工具与执行入口](../crates/winc-app/src/app/agent.rs) · [内置审查](../crates/winc-app/src/app/agent/review.rs) · [原生协议接入](../crates/winc-app/src/app/agent/codex.rs) · [官方 App Server](https://learn.chatgpt.com/docs/app-server)

## 一次本地任务能走多远

评估以用户能从 Agent 面板或 `winc --agent` 完成的操作为准。原编辑器的 Git、终端和语言服务器提供底层能力。下表标出模型能调用哪些能力、调用后能否恢复，以及哪些操作仍由外部运行时完成。

| 环节 | Winc 现有能力 | 使用边界或待补能力 |
| --- | --- | --- |
| 选择模型 | 「设置 → AI」按服务商管理协议、密钥与模型，可分页读取模型目录或手动添加。项目通道决定内置对话可见的模型和实际请求的连接。思考档位按服务商及模型保存，Codex 对话读取运行时目录 | 档位根据模型元数据、常见模型规则和手动覆盖生成。默认档使用服务端默认行为。模型请求、能力声明和思考参数通过本机回环端点验证。[项目通道](../crates/winc-config/src/config/ai.rs) · [思考能力](../crates/winc-config/src/config/ai/thinking.rs) · [模型目录](../crates/winc-editor/src/tools/ai/service.rs) |
| 理解项目 | 支持未保存缓冲区、选区、诊断、文件和图片引用、分层 `AGENTS.md`、技能及文本检索。内置模型可用 `inspect_symbol` 取得文件大纲、标识符定义与引用，历史中的文件位置可以点击 | 打开的文档有可用语言服务器时返回语义结果。未打开文件、没有对应服务器和独立命令行使用编辑器的语法候选，同名符号可能有多个候选。跨项目依赖、调用层级和类型层级仍待接入 |
| 计划与交互 | `/plan` 限制写入，计划清单可更新。运行中可以补充要求、停止、点选澄清问题或自由作答。后台任务可回到原会话处理。两种引擎用 `/goal` 设置、查询、调整预算、暂停、继续和清除目标 | 普通内置轮次最多调用 32 次本地工具。长期目标可以从回复继续执行，每次激活最多发出 48 次模型请求。模型报告完成或受阻后会停止，历史可以展开查看依据。达到上限、预算用尽或遇到中断后可从原会话继续。[Winc 内置目标](../crates/winc-app/src/app/agent/goals/builtin.rs) · [Codex 长期目标](https://learn.chatgpt.com/docs/use-cases/follow-goals) |
| 改文件与运行命令 | 内置支持精确替换和整文件写入。写入前可看差异，打开的文档改在缓冲区。shell 展示命令、逐次审批、流式输出并支持取消 | 即使选第三方模型，内置 shell 仍依赖已安装的 Codex CLI 提供系统沙箱。独立分发需要解决沙箱依赖和各平台验收 |
| 回看对话 | 问答按 Markdown 排版。成功的工具调用默认显示摘要，展开后可查看各次调用的参数和输出。代码可折叠与复制。失败命令优先显示诊断和可用的退出码，中断的流式回答有单独标识。支持跨消息选择、全文查找和本地图片预览 | 长命令日志独立保存，在查找、复制或查看全文时读取。重开会话先恢复可见历史，发送、压缩、续跑或按旧提问分叉时再加载较大的模型记录和压缩归档 |
| 管理会话 | 按项目持久化，支持恢复、重命名、归档、搜索、历史分叉和断线后继续。切换对话可让原任务继续运行。点击“继续此轮”或输入 `/retry` 会沿用原请求、工具结果与草稿。重开后也可操作 | 新版会话在放行内置写操作前保存调用。若进程退出时结果尚未记录，需要核对实际影响。缺少续跑记录的旧失败可重新提问或编辑后分叉 |
| 管理模型上下文 | 内置引擎按模型窗口预留工具和回复空间，可用 `/context N` 覆盖供应商公布的上限。自动或手动 `/compact` 会整理早先交流，保留可见历史和新分叉所需的原始模型记录 | 早期版本已压缩、且没有保存原始模型数据的会话，只能从所选位置之前的可见记录重建。摘要服务失败时，本轮可使用有界摘录。当前要求和最近工具结果单独超预算时会明确提示 |
| 检查与撤回 | 点击旧提问上的文件数可以回看该轮差异。支持文件、差异块以及最近一次有改动轮次的撤回，能处理二进制文件、符号链接和 Unix 权限 | 内置写入有准确前后版本。对本地 shell 和 Codex 使用项目文件快照，其他程序同期写入的差异要由用户选定。远端文件及数据库操作需要各自的恢复机制 |

实现与验收入口包括 [Agent 请求循环](../crates/winc-app/src/app/agent/job.rs)、[工具结果恢复](../crates/winc-app/src/app/agent/recovery.rs)、[编辑器上下文](../crates/winc-app/src/app/agent/context.rs)、[历史排版](../crates/winc-app/src/view/agent/history.rs)、[上下文压缩](../crates/winc-app/src/app/agent/compaction.rs)、[整轮撤回](../crates/winc-app/src/app/agent/undo.rs) 和 [沙箱命令执行](../crates/winc-editor/src/tools/shell/agent.rs)。

## 在对话历史里实际能看到什么

| 阅读场景 | 当前体验 | 下一处值得改进的地方 |
| --- | --- | --- |
| 在代码和对话间切换 | 顶部「+」可以新建会话或打开对话历史。代码与会话可以并排显示，两个不同会话也可分别滚动。各标签显示所属会话的执行或待批准状态。切换保留草稿，重开项目恢复分栏和所选标签 | 冷恢复时主动载入各窗格选中的会话。继续验收大量长历史一起恢复时的内存与耗时。同一会话在两个窗格打开时共享对话阅读位置。[顶部标签回归](../crates/winc-app/src/app/agent/tabs/tests.rs) |
| 跟随工具执行 | 连续成功的步骤合并成一行，摘要可同时显示读取、编辑、命令、网页检索和 MCP 等类型。单个成功步骤也默认收起。失败、运行中和等待审批的调用直接显示。展开状态可在重开后恢复 | 展开分组能查看各次调用，再展开参数与输出。搜索会打开匹配所在的分组。Codex 模式使用运行时提供的命令分类 |
| 审批并回看 MCP 调用 | 卡片显示服务名和工具名。审批可在编辑器打开完整的只读 JSON 参数。执行进度和失败原因在收起时可见，展开后参数和输出可独立折叠与复制。搜索可用实际工具名定位 | 结果丢失后可以核对效果并继续原轮。外部系统中的写入由对应服务管理，Winc 保存调用和结果供核对。[工具卡与审批回归](../crates/winc-app/src/app/snapshot/agent_panel/markdown.rs) |
| 查看 MCP 返回的媒体 | 卡片收起时显示附件数量。展开后可查看图片缩略图、打开原图或用系统应用播放音频。重新打开或分叉后沿用保存的附件 | 桌面支持 PNG、JPEG、GIF、WebP 和常见音频格式。每次保存最多 8 个附件，总计最多 8 MiB，超出范围或无法识别的内容会提示。[媒体回归](../crates/winc-app/src/app/agent/mcp/media/tests.rs) |
| 阅读回答与代码 | 顶层和嵌套围栏均有语言标签、语法高亮、复制和独立折叠。长代码可从预览打开全文。列表及引用保留缩进，嵌套详情逐层开合，宽表格可横向滚动 | 搜索能打开目标代码和上层详情，也能定位预览之外的行或表格列。折叠状态可重开、分叉。大量历史图片和非命令类工具结果还需要单独测量冷恢复 |
| 诊断失败的命令 | 收起时优先显示可识别的错误和退出码。长输出的历史卡片保留首尾预览，可后台复制和打开只读全文。`/find` 显示匹配行及附近内容，`/sessions` 可搜到只在日志中段出现的短语 | 单条收到的输出最多保存 32 MiB，超过时保留首尾并标记省略。旧会话能查看当时保存的内容。内置模型按 64 KiB 工具结果预算继续执行。[命令日志存储](../crates/winc-app/src/app/agent/logs.rs) · [桌面交互回归](../crates/winc-app/src/app/agent/logs/tests.rs) |
| 判断 Codex 是否还在工作 | 运行时自动重试时，输入框上方显示一行当前状态。点击可读完整原因，成功接收回复或停止后提示收起。连续重试会更新这一行，草稿保留，历史里只出现实际回复 | 出错后已结束的一轮仍由「继续此轮」处理。命令行 JSON 将运行中的重试报告为 `retry` 事件，最终结果有独立事件。[官方错误通知](https://learn.chatgpt.com/docs/app-server) |
| 回到原始文件与改动 | 文件链接能跳到行，本地图片可预览。旧提问右侧的文件数打开当轮差异，分支图标打开可编辑草稿。对话按所选提问截断，文件沿用当前版本，工作树分支有独立副本 | 本地项目分支共享当前磁盘内容。需要恢复某一轮的文件时，使用差异预览和相应的撤回操作 |
| 阅读审查结果 | 两种引擎的发现支持打开已保存的代码位置、标记已处理、备注及同范围复查。点击位置会核对上下文，代码已移动或删除时打开只读片段。差异放在可展开的工具卡里。Codex 报告还可复核某一项发现，重开和分叉保留报告及备注 | Codex 返回的原文保留可读格式。能匹配 Winc 保存的 Git 片段时提供位置链接。Git、单文件和整轮差异的行评论随提问发送，可折叠回看。[审查报告](../crates/winc-app/src/app/agent/review/report.rs) · [Codex 审查结果](../crates/winc-app/src/app/agent/review/report/native.rs) · [差异行评论](../crates/winc-app/src/app/agent/comments.rs) |
| 只用键盘阅读和选择技能 | Tab 和 Shift+Tab 在可见的历史控件间移动。Enter 或空格激活控件，翻页键和 Home、End 浏览长历史。横向表格在焦点落到滚动条时可用左右键。打开文件后 F6 回到历史，Esc 回到输入框。在输入框键入 `/` 可查找技能，上下键移动，Enter 或 Tab 补全草稿 | 键盘与辅助功能接口共用历史控件操作。[历史按键](../crates/winc-app/src/app/agent/selection.rs) · [技能补全](../crates/winc-app/src/app/agent/skills.rs) · [焦点状态](../crates/winc-app/src/layout/agent/keyboard.rs) |
| 划词和读屏 | 正文、代码、编辑器、预览与终端可拖选。对话划词和复制使用同样的渲染文字。标签与新建菜单、可见的历史、链接、工具和代码折叠、审批及输入框有可访问名称和操作 | macOS 使用 AppKit，Linux 使用 PRIMARY 提供划词。对话对外提供已排版的短选区，长内容可直接复制。更完整的自绘菜单、读屏软件操作和 Windows 运行验收仍待补齐。[选区发布](../crates/winc-app/src/app/selected.rs) · [辅助功能接口](../crates/winc-app/src/app/accessibility.rs) |
| 回看图片附件 | 两种引擎都保存提交时的本地图片。历史按内容读取可见缩略图，点击在只读标签中预览。「打开项目文件」可查看当前版本。重开项目或分叉后仍能回看保存的版本 | 旧会话中缺少图片版本记录的引用仍按项目路径预览。普通 Markdown 图片链接在渲染时读项目文件。[发送图片与只读预览](../crates/winc-app/src/app/agent/images/sent.rs) |

一万条混合消息的用例覆盖滚动、展开和新消息到达时的定位。发布构建整窗首帧只排版 10 条，查看中段时展开工具或收到新消息，原条目仍留在同一位置。磁盘恢复、全文检索及绘制的分别计时见下表。[界面回归](../crates/winc-app/src/app/snapshot/agent_panel.rs) · [跨消息选择](../crates/winc-app/src/app/snapshot/agent_panel/selection.rs) · [折叠状态与会话恢复](../crates/winc-app/src/app/agent/regression.rs)

另一个用例把 10,000 次连续读取折成一条，检查隐藏项的滚动高度和后续运行中、失败的卡片。逐处查找用例覆盖跨加粗文字的中文短语、超过预览长度的日志、前后循环、运行中新到达的匹配和草稿保留。[分组回归](../crates/winc-app/src/app/agent/activity/tests.rs) · [逐处查找回归](../crates/winc-app/src/app/agent/history/search/tests.rs)

330 像素侧栏的交互回归覆盖浅色主题的嵌套详情和深色主题的宽表格。测试从收起的父级搜索到内层中文短语，重开后核对各层的状态。表格测试横向滚动、拖动滚动条，再用查找定位到最右列，同时核对链接的点击区域与文字选择的位置。代码测试分别点击列表中的 shell 围栏和引用中的 Rust 围栏，核对复制内容和只读全文文档。关闭父级、追加消息、重开并分叉后，查找会展开目标围栏，保留另一个围栏的折叠状态。命中低对比度的语法色时，单独提高匹配文字的可读性。[Markdown 交互回归](../crates/winc-app/src/app/snapshot/agent_panel/markdown.rs)

长日志的浅色和深色用例通过模拟 app-server 分段送入约 267 KiB 输出，完成通知只返回退出码。项目搜索能找到日志中段的短语，切换两次匹配会在原输出块显示对应片段。复制与编辑器只读标签均核对了全部字节。重开和分叉沿用同一个归档，文件损坏或移除时保留预览并提示。内置引擎另用真实命令沙箱及回环模型测过断线重试，核对实际命令只执行一次、模型收到原有结果，以及归档中的诊断和退出码。[桌面日志回归](../crates/winc-app/src/app/agent/logs/tests.rs) · [内置重试回归](../crates/winc-app/src/app/agent/recovery/tests.rs)

连续成功的读取、编辑、命令和网页检索在 330 像素侧栏显示为一行摘要。回归覆盖点击展开、查找命中后打开分组、重开保留折叠偏好，以及相邻失败保留诊断和退出码。[摘要与交互回归](../crates/winc-app/src/app/agent/activity/tests.rs)

较大的模型记录和压缩归档会在需要时从不可变块读取。桌面加载期间可以停止或切换对话，较晚返回的结果由原会话和请求编号核对。新草稿会保留，归档损坏也仍可浏览已显示的历史。[存储实现](../crates/winc-app/src/app/agent/sessions/model_history.rs) · [恢复回归](../crates/winc-app/src/app/agent/model_loading.rs)

## 长历史和大项目的实际开销

在 Apple Silicon macOS 上，用仓库的 release 优化配置测量会话恢复和渲染。表中数值为三次的中位数。

| 场景 | 结果 | 测量范围 |
| --- | --- | --- |
| 从磁盘查找并打开会话 | 搜索 **32.1 ms**，选择结果 **79.1 ms** | 10,000 条可见消息和 10,000 条模型记录，包含长工具输出和图片数据。选择结果包括载入会话及建立本次会话内的搜索索引。共享内容有 834 块，共 2,295,185 字节，单份会话清单为 59,656 字节 |
| 从新进程恢复 10,000 条消息 | 按需读取后，项目及会话恢复从 **114.2 ms** 降至 **23.8 ms**，离屏首帧从 **129.8 ms** 降至 **38.1 ms**，峰值 RSS 从 **78.6 MiB** 降至 **55.2 MiB** | 两组各用三个独立进程打开同一份历史，包含 10,000 条可见消息及约 9.39 MiB 模型文本。基线在首帧前读取模型记录。两组首帧均排版 10 条，首次会话内查找约 20 ms。操作系统可能已缓存文件，测量使用离屏渲染 |
| 已载入长历史后第一次绘制 | **18.5 ms**，只排版 **10 条** | 单独的 10,000 条混合消息，计时从内存数据构造完毕开始，绘制 1280 × 820 逻辑像素的整窗 |
| 从新进程恢复 128 条长命令日志 | 项目及会话恢复从 **66.5 ms** 降至 **15.3 ms**，离屏首帧从 **91.5 ms** 降至 **33.9 ms**，峰值 RSS 从 **58.5 MiB** 降至 **51.1 MiB** | 33.34 MiB 原生命令输出，按原方式保存 64 KiB 摘录或使用新版归档。恢复时载入的可见历史文字从 8.00 MiB 降至 512.6 KiB，两组首帧都排版 20 条。重复度较高的完整输出在对象库占 299.2 KiB。[测量用例](../crates/winc-app/src/app/agent/logs/tests/timings.rs) |

磁盘搜索用例走保存、分叉、搜索、选择结果的实际入口，新进程用例从打开项目进入会话恢复。含多张图片和大量模型记录的生产会话仍需另测。[磁盘搜索与新进程测量](../crates/winc-app/src/app/agent/regression.rs) · [可见区域绘制测量](../crates/winc-app/src/app/snapshot/agent_panel.rs)

桌面里的内置 shell 与本地 Codex 对话共用文件快照。执行前，Winc 将不超过 64 KiB 的文件按内容去重，分成最大 512 KiB 的批次压缩。较大的文件采用流式复制。执行后逐文件核对内容哈希，只把有实际改动的前后版本存进会话对象库。命令行单独运行时没有桌面会话的撤回存储。[快照与归档](../crates/winc-app/src/app/agent/checkpoint/capture.rs) · [批次存储](../crates/winc-app/src/app/agent/checkpoint/pack.rs) · [命令行入口](../crates/winc-app/src/app/agent/headless.rs)

每个项目只修改一个 4 KiB 文件。原始样本的每个文件有不同编号，其余字节多为零。另测每个文件都填充伪随机字节的样本，以区分目录操作和内容压缩的收益。

| 规模与内容 | 执行前准备 | 执行后检查与归档 | 每轮两阶段合计 | 临时内容大小 |
| --- | ---: | ---: | ---: | ---: |
| 100 个编号文件，改进前 | 20.9 ms | 14.2 ms | **35.2 ms** | 400 KiB |
| 100 个编号文件，改进后 | 9.0 ms | 15.9 ms | **27.6 ms** | 2.1 KiB |
| 10,000 个编号文件，改进前 | 2.20 s | 1.16 s | **3.32 s** | 39.1 MiB |
| 10,000 个编号文件，改进后 | 0.58 s | 0.53 s | **1.10 s** | 211 KiB |
| 10,000 个伪随机文件，改进后 | 0.73 s | 0.53 s | **1.27 s** | 39.1 MiB |

合计取三次成对计时的中位数。临时内容按文件长度统计，操作系统缓存和块分配会影响实际磁盘 I/O。每次计时后都执行撤回并逐字节核对。独立回归覆盖跨批次文件、重复内容、大文件及刻意保留原修改时间的等长改动。[计时与撤回回归](../crates/winc-app/src/app/agent/checkpoint/tests.rs)

## Codex 运行时与平台能力

| 能力 | 当前可用入口 | 与 Codex 的差距 |
| --- | --- | --- |
| Codex 接入 | `/codex` 通过 app-server 运行。按旧提问分叉时，Winc 在发送前核对新线程的最后一个原生轮次。支持流式事件、审批、补充指令、差异及上下文用量反馈 | 旧会话会尝试按提问顺序匹配原生历史。原线程不可用时可用 Winc 保存的历史重建上下文，重建范围取决于旧格式记录的内容。[App Server](https://learn.chatgpt.com/docs/app-server) |
| 账户 | `/account` 查询 Codex 认证方式、ChatGPT 套餐及运行时返回的配额窗口。操作菜单可在本机对话发起 `/account login`，由 Codex 处理浏览器回调 | 配额视图显示查询时的快照。账户协议通过模拟服务和本机 CLI 验证。[Winc 账户实现](../crates/winc-app/src/app/agent/codex/account.rs) · [账户接口](https://learn.chatgpt.com/docs/app-server) |
| 项目与执行权限 | 输入框下方有「请求批准」「帮我批准」「完全访问权限」。选择按项目保存，从下一轮生效。请求扩权的内置命令会说明访问范围，Codex 自动审查的决定和理由可展开回看 | 内置自动审批适用于常规工作区文件编辑，Codex 使用运行时审查器。完全访问使用运行时的全权限配置。`/permissions` 提供只读和两档工作区写入。沙箱路径、域名及组织规则由运行时执行。[Winc 项目权限](../crates/winc-app/src/app/agent/permissions.rs) · [Codex 审批模式](https://learn.chatgpt.com/docs/permission-modes) |
| 代码审查 | 两条路径都支持 `/review`、`branch`、`commit` 和 `custom`。内置引擎核对发现的优先级和改动行。Winc 从 Codex app-server 的审查文本中读取可识别的发现，用启动时的 Git 片段核对位置。同范围复查显示新增和仍存在的发现，点击「复核此项」可让原生审查器只核对选中的问题。差异的行评论随下一条消息发送 | 内置审查可引用新的改动行证明修复。Codex 的同范围复查把未重复出现的发现列为待核对，单项复核会另存审查器的判断和依据。无法对齐到本地片段的发现保留位置文本。跨文件证据追踪仍待接入。[官方审查界面](https://learn.chatgpt.com/docs/code-review?surface=app) · [官方审查接口](https://learn.chatgpt.com/docs/app-server#review) |
| 长期目标 | Codex 模式由 app-server 推进持久化目标，Winc 在激活前核对线程和项目权限。内置目标随 Winc 对话保存，可复用已收到的工具结果。输入框上方分行显示状态、用量与目标，点击可查看耗时和完成依据 | 内置目标对每次模型请求记账，缺少用量时显示估算。进行中的请求可能超预算，之后停止发起调用。内置 CLI 能在单次进程中完成目标，跨进程管理目前由 Codex CLI 或 Winc 桌面会话提供。[目标协议](https://learn.chatgpt.com/docs/app-server#manage-a-thread-goal) |
| 网页检索 | `/web` 可用 Codex 或提供托管检索的 Responses 供应商，工具记录包含来源 | 其他内置模型协议缺少通用网页检索，输入网页地址后从浏览器验证页面行为的流程也待接入 |
| Git 工作树 | `/worktree` 新建独立对话，`/worktree diff` 与 `apply` 预览并带回文件。`/handoff worktree` 和 `/handoff local` 移动当前对话，保留会话 ID、草稿和原生线程，返回时复用同一工作树 | Winc 以项目目录为范围传递已保存的文件。首次复制暂存状态，后续保留两端各自的暂存区与分支。Codex 还支持交接命名分支、按 `.worktreeinclude` 复制指定的忽略文件，以及托管工作树的回收和恢复。[工作树与 Handoff](https://learn.chatgpt.com/docs/environments/git-worktrees) |
| MCP 与技能 | 内置引擎从用户配置注册 stdio 和 Streamable HTTP 服务，按项目开放，通过 `/mcp` 发现工具并逐次审批。HTTP 可用环境变量或浏览器 OAuth。`/mcp resources` 浏览资源与模板，`/mcp read` 保存当前快照，`/mcp watch` 在第一次匹配更新后保存新快照。工具卡可保留运行时传来的图片和音频，标准表单支持逐项填写、核对和取消 | 内置资源请求由用户触发，模板可复制后填写。HTTP 订阅在同一会话内用 `Last-Event-ID` 恢复通知流，等待可取消。Codex 扩展表单使用 JSON 输入，音频显示依赖运行时送达原件。持续订阅、模板参数交互和更多 OAuth 流程的回环覆盖仍待完成。[内置 MCP](../crates/winc-app/src/app/agent/mcp.rs) · [资源订阅](../crates/winc-app/src/app/agent/mcp/client/watch.rs) · [表单协议](https://modelcontextprotocol.io/specification/2025-11-25/client/elicitation) · [媒体内容规范](https://modelcontextprotocol.io/specification/2025-11-25/server/tools#content)
| 多 Agent | 内置引擎可从父任务派发、列出、等待和取消只读子任务，每轮最多派发 8 个，同时运行 4 个。子任务用量计入长期目标，历史可打开结果、工具详情和只读对话。`/subagents` 可找到两种引擎当前会话的子任务 | 内置子任务沿用父任务模型，可读取它可见的项目文件和未保存的缓冲区。独立角色、模型、可写工作区和追加指令待接入。Codex 子任务只读详情显示最近 12 个已保存轮次。[内置调度](../crates/winc-app/src/app/agent/delegation.rs) · [原生子任务详情](../crates/winc-app/src/app/agent/codex/children.rs) · [Codex 子代理](https://learn.chatgpt.com/docs/agent-configuration/subagents) |
| 跨会话记忆与项目定制 | Winc 能恢复旧对话、分叉，内置引擎可读取项目指令和技能 | 内置引擎缺少让新对话自动复用旧对话经验的记忆库、逐对话使用开关和清除入口，也没有项目级工具执行前后钩子。官方运行时可从自己的配置加载这类能力。[本地记忆](https://learn.chatgpt.com/docs/customization/memories) · [项目钩子](https://learn.chatgpt.com/docs/config-file/config-advanced) |
| 本地后台任务 | `/tasks` 能跨项目找到当前任务，优先显示需要用户处理的对话 | 退出 Winc 时会保存历史并中断运行。再打开会话可处理保留下来的中断记录。[后台任务](../crates/winc-app/src/app/agent/tasks.rs) |
| 命令行 | `winc --agent --json` 可用于脚本，`--interactive` 可在终端答复和审批 | CLI 的 `--resume`、`--fork` 选择官方 Codex 线程，第三方模型的 CLI 任务还不能按桌面会话 ID 跨进程恢复。[命令行入口](../crates/winc-app/src/app/agent/headless.rs) |

Winc 的入口与执行位置可分别在 [面板命令](../crates/winc-app/src/app/agent/commands.rs)、[Codex 协议适配](../crates/winc-app/src/app/agent/codex.rs)、[工作树](../crates/winc-app/src/app/agent/worktree.rs) 和 [后台任务](../crates/winc-app/src/app/agent/tasks.rs) 中核对。

本地页面验收仍缺少原生浏览器操作。托管 PR 导入和结果回传属于团队集成。[官方功能目录](https://learn.chatgpt.com/docs/features)

## 后续开发优先级

这里按本地开发者完成真实任务时受到的影响排序。第三方模型和官方 Codex 运行时分别验收。

| 优先级 | 开发内容 | 验收场景 |
| --- | --- | --- |
| P1 | 进一步降低长对话恢复成本 | 为可见历史逐段加载，测量包含多张图片和大量非命令工具结果的会话在重开及全文查找时的内存和耗时 |
| P1 | 本地跨平台验收 | 在 Windows 和 Linux 的发布构建中验证工具审批、历史、剪贴板以及工作树 |
| P2 | 可配置的子任务与持续协作 | 按角色和模型派发，在子对话追加指令并查看更新。可写子任务在独立工作树运行，父任务可以审阅其改动 |
| P2 | 扩展读屏覆盖 | 验证 VoiceOver、Orca、Narrator 的完整导航，覆盖 Agent 的其他自绘菜单与编辑器交互 |
| P2 | MCP 持续订阅和模板参数交互 | 在后台接收多次资源更新，覆盖重开和会话失效后的恢复。用回环 OAuth 服务验证授权刷新、权限变更与退出登录 |
| P2 | 记忆、钩子与通用检索 | 新会话可以按项目开关复用或清除经验，工具执行前后的钩子可观测。用无托管搜索的模型完成一次带来源的检索 |
| P2 | 本地浏览器验收和代码审查 | 在本机页面复现交互并保留证据，代码审查能够在多个文件之间追踪依据 |
| P2 | 内置 CLI 会话恢复 | 重开进程后按 Winc 会话 ID 继续内置模型轮次，并复用已有工具结果 |
| P2 | 扩展工作树管理 | 验证命名分支的迁移、按清单复制忽略文件、归档后回收工作树并从快照恢复 |
| P2 | 大型工具结果与代码导航扩展 | 为非命令类工具结果按需加载，复测多张图片的冷恢复。在本机语言服务器中验证跨项目定义、调用层级和类型层级 |
| P2 | 降低超大仓库每轮全盘读取的成本 | 在十万文件、压缩资源与多进程写入的真实项目中计时，核对改名、权限、等长变更和撤回后的原始字节 |

## 已有的本地验收依据

1. **断线后的续跑已通过本机实测。** 内置引擎将原调用 ID 和结果交回模型。测试让命令追加一行并断开模型响应，恢复后模型再次要求执行同一命令，文件最终只有一行。若批准后缺少结果，用户可记录实际结果，或用 `/unapplied` 确认操作尚未发生。Codex 对话会核对原生线程，已完成的回复可直接取回，失败轮次可携带工具记录继续。本地图片附件在首次提交时保存副本，原文件修改后仍可重发同一份图片。`/review` 等运行时管理命令仍可从命令入口重试。[内置续跑回归](../crates/winc-app/src/app/agent/recovery/tests.rs) · [Codex 恢复逻辑](../crates/winc-app/src/app/agent/codex/retry.rs)
2. **历史界面的分组、查找和错误诊断有独立验证。** 浅色和深色窄侧栏里，连续读取的摘要、失败原因、退出码和回答可以同时阅读。同一份长日志里的多处关键词可以逐个定位，复制和「查看全文」使用保存的整段内容。[历史块读取](../crates/winc-app/src/app/agent/sessions/blocks.rs) · [工具摘要与折叠](../crates/winc-app/src/app/agent/activity/tests.rs)
3. **自动重试有原生运行时验证。** 本机模型连续三次返回 HTTP 503，第四次成功。Winc CLI 收到三次 `retry`、一个最终回答，以状态码 0 结束。侧栏交互测试核对连续通知只占一行、可点击查看完整错误、草稿保留，以及正常输出和停止时提示收起。[运行时适配](../crates/winc-app/src/app/agent/codex.rs) · [侧栏回归](../crates/winc-app/src/app/snapshot/agent_panel.rs)
4. **内置符号工具通过实际语言服务器验证。** 回环模型通过 Chat Completions 连续请求大纲、定义和引用，Winc 将请求送入本机 clangd。被查询的函数调用只存在于未保存的 C 文档中。模型收到了头文件里的定义和缓冲区里的调用位置，列号按 Unicode 字符核对。没有语言服务器时，另测了注释和字符串过滤、结果上限及点击含中文、空格和百分号的文件路径。[工具实现](../crates/winc-app/src/app/agent/symbols.rs) · [模型往返与界面回归](../crates/winc-app/src/app/agent/symbols/tests.rs)
5. **内置审查通过编辑器和 CLI 的实际入口。** 未提交审查分别读取暂存、未暂存和未忽略的新文件。分支审查比较共同祖先与当前 `HEAD`，提交审查比较指定提交与第一父提交，根提交与空内容比较。自定义要求应用于未提交改动。打开仓库子目录时，发送给模型的代码限于该项目。每项发现必须引用保存差异中的实际改动行。无效行号可重试，二进制、大文件、冲突和超过上限的范围会提示覆盖不全。当前每轮最多比较 64 对文件版本，单个版本最多读取 256 KiB，文本片段总量约 48 KiB。模型依据差异及相邻上下文分析，审查回合采用只读权限。[差异采集](../crates/winc-app/src/app/agent/review/evidence.rs) · [结果校验与定位](../crates/winc-app/src/app/agent/review.rs)

面板测试先让回环模型返回越界行号，改写磁盘文件并重开会话，再用 `/retry`。模型收到的差异与原先一致。点击有效发现打开已保存的只读片段。恢复原文件后，再次点击会跳到工作文件的同一行。重开后仍可看到已处理标记和备注，分叉也会保留备注。点击「重新审查」时保留输入框草稿，复查读取新改动并显示具体修复行。另一用例同时核对新增、仍存在、修复已核对和待核对，来自其他暂存层的行不会被用来确认旧问题的修复。[端到端面板回归](../crates/winc-app/src/app/agent/review/tests.rs)

6. **历史键盘操作在 330 像素侧栏通过交互回归。** 回归沿历史控件顺序展开读取分组、折叠引用中的 Rust 代码、复制全文、打开文件第二行并恢复原链接焦点。另验证反向移动、翻页、返回开头、横向操作宽表格和保留输入框草稿。[键盘与历史截图回归](../crates/winc-app/src/app/snapshot/agent_panel/markdown.rs)
7. **账户操作通过协议和 CLI 验收。** 使用已安装的 CLI 生成 app-server 协议，核对账户、配额和登录通知字段。模拟服务验证了套餐与多个配额窗口、浏览器回调匹配、取消请求和登录地址校验。`winc --agent --codex --json "/account"` 的端到端用例只发送账户请求，返回配额信息，账号邮件不进入输出。登录成功和取消均通过模拟服务验证。[账户协议回归](../crates/winc-app/src/app/agent/codex/account.rs)
8. **项目权限通过两个临时项目和真实命令沙箱验收。** 在 Codex CLI 0.172.0 上核对只读、项目内外写入、禁网和回环联网，以及重开、分叉和工作树交接。即使原生配置曾允许写入额外目录，切换到 Winc 的工作区权限也会替换并核对允许写入的根目录。内置命令的两档工作区写入权限把沙箱默认可写的共享临时目录设为只读，位于临时目录内的工作区仍可写。内置回环模型在重开后重试仍会拒绝当前设置禁止的工具。330 像素侧栏收起时显示原因，展开后可复制参数。对于 app-server 在进程启动时漏报的失败命令，Winc 从本机 Codex 当前轮次的记录补齐卡片，并按调用 ID 去重。该补记需要本机 Codex 保存对应记录。[权限回归](../crates/winc-app/src/app/agent/permissions/tests.rs) · [真实 app-server 回归](../crates/winc-app/src/app/agent/codex/real_forks.rs) · [命令沙箱回归](../crates/winc-editor/src/tools/shell/agent.rs) · [上游命令事件缺失](https://github.com/openai/codex/issues/60470) · [最小权限档的临时目录行为](https://github.com/openai/codex/issues/61204)
9. **Codex MCP 登录通过协议和回环授权验收。** Winc 回归验证了登录编号、服务名和线程匹配，覆盖取消、无效链接和必需服务阻塞线程启动的情况。使用安装的 Codex CLI 和本机模拟 OAuth 服务，完成了服务发现、动态客户端注册、PKCE 回调和令牌兑换。重开运行时后重新发现必需服务并调用工具成功，Winc CLI 的 `/mcp` 显示了授权状态和工具。授权链接的查询参数仅用于打开浏览器，历史卡片保留服务名和结果。[Winc MCP 协议回归](../crates/winc-app/src/app/agent/codex/mcp/tests.rs) · [App Server MCP 登录](https://learn.chatgpt.com/docs/app-server)
10. **内置 MCP 用本机进程和回环服务验收。** stdio 覆盖分页、环境变量继承和拒绝后无执行。Streamable HTTP 覆盖协商协议版本、JSON 与持续 SSE、会话过期后重连以及关闭会话。OAuth 回归覆盖挑战解析、OIDC 回退、动态注册、拒绝伪造回调、PKCE 兑换、刷新和退出登录，测试使用内存凭据库。Winc 可执行文件通过四种模型协议分别接到两次原生工具请求。每种协议各拒绝一次、允许一次，回传结构化结果，回显的环境变量凭据在输出和模型历史中被遮盖。另核对了无人值守模式的调用拦截和按项目过滤的 `/mcp` 列表。批准后服务断开可在重开对话后核对，保存的工具身份和原调用结果可以用于续跑。[协议与 OAuth 回归](../crates/winc-app/src/app/agent/mcp/tests.rs) · [断线恢复回归](../crates/winc-app/src/app/agent/recovery/tests.rs)
11. **差异行评论通过两个执行入口验证。** 在并排视图评论删除行，在单栏评论新增行。整轮面板核对有两个差异块的 CRLF 文件、中文文件名以及准确的原始行号。评论会在整轮和单文件视图中标记，并能重开编辑。磁盘改写后，模型仍收到审阅时的片段。模拟 app-server 收到了同类上下文。330 像素侧栏验证了待发送入口、代码片段折叠和分叉留存。[差异评论回归](../crates/winc-app/src/app/agent/comments/tests.rs)
12. **两个引擎已执行跨轮目标。** 内置引擎的回环测试覆盖自动推进、用量累计、预算停止、暂停、重开、提高预算、复用工具结果和清除。Winc 可执行文件在四种模型协议上均完成目标并收到验证依据。用隔离配置运行 Codex CLI 0.172.0 验证了原生目标在两次执行中分别跑两轮，重开和调高预算后仍沿用同一线程，查询与清除只访问记录。模拟运行时另核对了暂停及线程权限不匹配时拒绝激活。[内置目标回归](../crates/winc-app/src/app/agent/goals/tests.rs) · [原生目标回归](../crates/winc-app/src/app/agent/codex/goal/tests.rs)
13. **原生子任务导航通过协议与界面回归。** 两种子任务事件均可从父对话的历史卡片查看。重开父对话后实际点击子任务，打开带用户提问和回答的只读标签。Winc 通过 `thread/read` 核对父线程，再读取最近轮次，拒绝不相关的线程。另核对了旧对话从保存的工具结果提取子任务链接。[子任务回归](../crates/winc-app/src/app/agent/codex/children/tests.rs)
14. **内置子任务通过四种模型协议的 CLI 验收。** Chat Completions、Responses、Messages 和 Interactions 的回环端点均收到重叠的子任务请求，父任务等待并汇总了两份结果。Chat Completions 另测等待任一项和定向取消。面板验证了未保存缓冲区、取消父任务、阻止子任务写入、失败记录、重开后复用结果、共享预算和 `/subagents` 菜单。330 像素侧栏可展开子任务的 Markdown 和代码，也可打开只读子任务标签。[内置子任务回归](../crates/winc-app/src/app/agent/delegation/tests.rs)
15. **Codex 发现的逐项操作通过协议与界面回归。** 窄侧栏里的审查报告显示优先级、文件行号、代码标识符和备注。文件改动后仍能打开旧片段。同范围复查读取当前改动并识别仍存在的发现。单项复核向原生审查器发送该发现、原范围和引用行。重开后已处理标记与备注仍在，两个复查入口都保留输入框草稿。Winc CLI 使用 Codex 0.172.0 与回环模型复验了四个审查范围。项目内发现绑定到正确的 Git 版本。项目外发现、暂存层无法确定的引用保留位置文字，未重复出现的发现保持待核对。[原生审查回归](../crates/winc-app/src/app/agent/review/report/native/tests.rs) · [Codex 0.172.0 审查文本格式](https://github.com/openai/codex/blob/rust-v0.172.0/codex-rs/protocol/src/review_format.rs)
16. **内置 MCP 资源通过实际会话入口验收。** 330 像素面板可浏览两页资源、复制 URI 模板、点击资源读取并展开带语法高亮的结果，也可在只读标签查看文本。在草稿附上资源后重开会话，回环模型收到了原先保存的文本，MCP 服务只收到最初的一次读取请求。Winc CLI 用本机 Streamable HTTP 服务验收了资源分页、模板、文本和二进制元数据，以及 JSON 与纯文本输出。两个入口均核对了服务按项目过滤和凭据遮盖。面板另验证了只读权限，CLI 另验证了 HTTP 会话回收。[资源回归](../crates/winc-app/src/app/agent/mcp/resources/tests.rs)
17. **MCP 表单在桌面、CLI 和已安装的 Codex 运行时通过验证。** 330 像素面板覆盖了分页选项、默认值、无效字段校验、返回修改、提交前核对和保留原草稿。表单卡片记录请求、字段及处理结果。Streamable HTTP 验证了填写时间超过网络超时后继续接收工具结果。stdio 验证了服务撤回请求时退出填写。Winc CLI 对回环服务执行了提交、拒绝、取消和资源读取表单。Codex 0.172.0 通过实际 app-server 先确认工具调用，再将服务表单的回答回给 MCP 服务。[表单与界面回归](../crates/winc-app/src/app/agent/mcp/elicitation/tests.rs) · [两种传输回归](../crates/winc-app/src/app/agent/mcp/tests.rs)
18. **MCP 图片和音频可以随工具历史保留。** 330 像素侧栏用实际 stdio 资源服务验证了图片、音频和对应 URI 的摆放。分叉后移除服务端结果文件，重开仍可点击缩略图打开原件。二进制内容按哈希存入项目的对话数据。回归覆盖重复内容、大小上限、格式不符、已知凭据和保存文件损坏，以及 Codex 原生工具结果里的服务名和错误原因。[媒体回归](../crates/winc-app/src/app/agent/mcp/media/tests.rs) · [Codex 工具结果回归](../crates/winc-app/src/app/agent/codex/tests.rs)
19. **MCP 更新订阅与媒体输出。** HTTP 回环服务验证断开后带上原事件 ID，忽略无关 URI，在匹配的更新后只读取一次并取消订阅。stdio 验证点击停止对应的取消路径。Winc CLI 对回环服务核对图片和音频摘要以及二进制内容省略。真实 Codex 0.172.0 在测试模型声明支持音频时回传两种媒体，默认模型把音频替换成文字。[订阅回归](../crates/winc-app/src/app/agent/mcp/tests.rs)
20. **顶部会话标签。** 终端模块关闭时，离屏界面通过实际点击顶部「+」新建会话和从历史重开会话，验证两个会话与代码文件同栏，切换保留各自草稿，重开项目恢复原选中标签。会话内查找在编辑区显示，并保留草稿。[会话回归](../crates/winc-app/src/app/agent/tabs/tests.rs)
21. **三档审批。** 内置回归核对常规文件编辑自动放行、敏感文件和 shell 保留人工确认，以及先保存待执行记录再放行。隔离的 Codex CLI 0.172.0 实测覆盖模式切换、工作区边界以及全权限下访问项目外的临时文件和回环服务。模拟的自动审查决定及拒绝理由通过协议回归，可在历史中展开。[内置审批回归](../crates/winc-app/src/app/agent/permissions/tests.rs) · [真实 app-server 回归](../crates/winc-app/src/app/agent/codex/real_forks.rs)
22. **分栏中的会话。** 离屏界面验证代码与会话并排、两个会话各有草稿和滚动位置。首次点击非焦点窗格里的代码控件可折叠对应围栏，后台会话完成后可继续滚动阅读。重开项目时，两边恢复各自选中的标签，后台载入保留项目当前会话。各窗格的图片独立刷新。两个模拟审批同时等待时，点击只送达对应会话，旧卡片无法批准替换后的新请求。[分栏回归](../crates/winc-app/src/app/agent/tabs/tests.rs)
23. **本地图片保留发送时的版本。** 内置引擎和通过 Codex CLI 0.172.0 运行的对话都向回环模型先后发送了同一路径的两张图片。实际点击历史缩略图和项目文件链接，核对了不同版本的像素。删除原文件后，重开与分叉仍显示保存的图片。改写保存副本时，历史显示附件不可用。[提交与界面回归](../crates/winc-app/src/app/agent/images/sent/tests.rs)

## 验证范围

Agent 改动维护在 WiCode 的 `codex/wicode-agent` 分支，原始开发基点是 Winc 的 `eb63fd54`，已通过 Git 合并同步到 Winc `dev` 的 `10b9a827`。仓库已有跨平台 CI 配置，当前分支的 Linux 和 Windows 发布构建仍待本地验收。[上游同步说明](../README.zh-CN.md#同步-winc-上游) · [CI 工作流](../.github/workflows/ci.yml)

工作树交接已在临时 Git 项目验证。用同一 Winc 会话和同一 Codex 原生线程完成本地 → 工作树 → 本地，两种引擎的实际 `pwd` 输出均匹配对应目录。另测了同文件混合暂存、未跟踪文件、二进制文件、项目子目录、独立改动、未保存缓冲区、冲突、取消和中断后重试。重开后再次转到工作树，仍使用原来的 checkout、草稿及代码折叠状态。[工作树回归](../crates/winc-app/src/app/agent/worktree/tests.rs) · [真实 app-server 回归](../crates/winc-app/src/app/agent/codex/real_forks.rs)

在 330 像素侧栏核对了上下文百分比、思考档位和 `/` 技能菜单。临时项目验证了通道在重开后保留，浏览其他服务商时当前通道仍可独立使用。模型目录回环测试覆盖分页游标、凭据、窗口上限和 Claude 思考能力。Winc CLI 用目录和多个共享该目录的项目文件验证了四种协议的请求地址、密钥和思考参数，并检查了服务商删除后的请求停止行为。原生模型档位用模拟目录核对，服务端新增的档位可原样使用。[界面回归](../crates/winc-app/src/app/snapshot/agent_panel.rs) · [请求回归](../crates/winc-editor/src/tools/ai/tests.rs) · [原生目录回归](../crates/winc-app/src/app/agent/codex/tests.rs)

在 Apple Silicon macOS 上使用独立临时目录，以 2 个测试线程运行全工作区 Rust 测试，结果为 **3,571 项通过、0 项失败、67 项默认忽略**。格式检查、全工作区全目标 Clippy 和 Winc 构建通过。项目权限、工作树交接、原生分叉、断线恢复、真实 clangd、Codex 附件提交、原生命令日志补抓和内置引擎长日志重试另有独立验收。

辅助功能与划词专项在 macOS 上通过 16 项，在 Linux ARM64 容器通过 13 项。AppKit 探针能读取中文与 emoji 选区，确认披露按钮的原生点击回调和展开状态。在 Linux 的 X11 窗口里，进程外 AT-SPI 客户端读取了正文和代码，并展开工具摘要。鼠标松开后，从 PRIMARY 核对了「词典 😀」和完整代码行。回归还覆盖了链接、跨消息选区、分页、跨窗格操作、失效的审批控件和顶部的标签菜单。Windows x64 GNU 目标通过全工作区全目标交叉检查。[辅助操作回归](../crates/winc-app/src/app/accessibility/tests.rs) · [划词回归](../crates/winc-app/src/app/snapshot/selected.rs) · [跨消息拖选](../crates/winc-app/src/app/snapshot/agent_panel/selection.rs)

先前的 8 组端到端脚本有 17 个通过场景，覆盖四种模型协议、审批、终端答复、会话恢复、官方代码审查及 MCP 列表和重载。内置审查已用 Winc 可执行文件在 Chat Completions、Responses、Messages 和 Interactions 四种回环端点复验，各自返回了含中文文件名、行号和优先级的 `review` JSON 事件。四个原生审查范围已在 Codex CLI 0.172.0 的 app-server 测通。另行运行过 6 项内置续跑测试和 1 项真实运行时续跑测试，核对原始工具结果、图片、权限，以及已完成回答的取回。模型服务均使用本机回环测试端点。Windows、Linux 的本地发布环境仍需分别验收。[命令行入口](../crates/winc-app/src/app/agent/headless.rs) · [内置分叉回归](../crates/winc-app/src/app/agent/branching/tests.rs) · [官方运行时回归](../crates/winc-app/src/app/agent/codex/real_forks.rs) · [改动与撤回回归](../crates/winc-app/src/app/agent/checkpoint/tests.rs)
