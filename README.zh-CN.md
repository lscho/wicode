<p align="center">
  <img src="./crates/winc-app/assets/icon.svg" alt="WiCode" width="128" />
</p>

<h1 align="center">WiCode</h1>

<p align="center">
  更轻、更快、更顺手的桌面编辑器。
</p>

<p align="center">
  <a href="./README.md">English</a> | 简体中文
</p>

<p align="center">
  <a href="./LICENSE"><img alt="License" src="https://img.shields.io/badge/License-GPL--3.0--or--later-blue" /></a>
  <a href="https://github.com/DEEIX-AI/cpui"><img alt="Built with CPUI" src="https://img.shields.io/badge/Built%20with-CPUI-6e40c9" /></a>
  <img alt="Rust" src="https://img.shields.io/badge/Rust-2024-b7410e" />
  <img alt="macOS、Windows 和 Linux" src="https://img.shields.io/badge/Platforms-macOS%20%7C%20Windows%20%7C%20Linux-555" />
</p>

## 概述

WiCode 基于 [Winc](https://github.com/DEEIX-AI/Winc)，使用 Rust 和 [CPUI](https://github.com/DEEIX-AI/cpui) 构建，并集成本地项目智能助手。

以下性能数据来自上游 Winc 的 macOS 测量。

| 指标 | 结果 |
| --- | --- |
| 冷启动到第一帧 | 95 ms |
| 打开 100 MB 文件时的内存占用 | 35 MB |
| 打开 3.9 GB、4100 万行的文件 | 154 ms |
| 按键到画面更新 | 1.0 ms |
| 滚动时每帧耗时 | 0.6 ms |

在 macOS 上测得，随硬件和系统负载略有不同。

## 功能

| 方面 | 能力 |
| --- | --- |
| 编辑 | 多光标、查找替换、拆分窗格、系统输入法、GB 级文件中流畅滚动、交互式颜色选择器，以及可用于预览、文件树和 Git 日志的 Vim 模式 |
| 语法 | 常见编程语言、标记语言、数据和配置格式的高亮，以及不依赖语言服务器的跳转定义和查找用法 |
| LSP | 语言服务器协议支持：补全、悬停提示、诊断、内联提示、跳转定义、查找引用、重命名和代码操作，支持内置及项目级自定义服务器 |
| 格式化 | 调用 rustfmt、Prettier、Black、Ruff、gofmt 等外部工具格式化整个文件 |
| 预览 | 支持实时编辑、大纲、公式和 Mermaid 图的 Markdown 预览，以及图片、SVG、PDF 和 LaTeX（macOS 和 Windows；Linux 上预览 PDF 需安装 poppler-utils）、Word 文档、表格，随时切回源代码 |
| Git | 多仓库与工作树支持、并排差异（词级高亮）、在一个标签页中查看全部未提交的更改、暂存区或勾选提交、按块暂存、推送、含分支树与工作区对比的提交图、逐行追溯 |
| 项目 | 文件树、快速打开、遵循 `.gitignore` 与 `files.exclude` 的项目搜索，可在侧栏或对话框中使用，结果以列表或树形显示 |
| 终端 | 内置终端，支持拆分窗格、标签页组、独立浅/深色主题，自动加载项目内的 Python 虚拟环境；在 `.wicode/run.json` 中保存运行配置，或在终端中直接运行当前的 Python、shell 脚本 |
| 远程 | SSH 远程：在 Linux、macOS 和 Windows 主机的目录中编辑、搜索、格式化、使用 Git 和终端；Windows 上可打开 WSL 发行版中的目录 |
| 插件 | 可扩展插件系统，支持自定义命令、主题、语言和语言服务器 |
| 界面 | 多套内置浅色和深色主题，支持用 JSON 文件自定义主题，完整的英文、简体中文和繁体中文界面 |
| 模块 | Git、终端、SSH 远程、LSP 和插件均可单独关闭；首次启动时在开始页设置外观、主题、语言和模块 |
| 更新 | 应用内更新需要发布渠道和签名密钥，本地构建默认不启用 |

触摸屏上可点按按钮和定位光标、双击选词、滑动滚动、拖动滚动条和分隔条，长按 500 毫秒打开右键菜单。Windows 上的标题栏和窗口边缘也支持触摸操作，吸附效果与鼠标一致。

图片、SVG 和 PDF 预览可按住 Ctrl（macOS 为 ⌘）滚动、双指捏合，或按 Ctrl/⌘ 加 `+`、`-`、`0` 缩放，鼠标所指的位置保持不动。放大后滚动或拖动查看，双击恢复适应窗口。

要让某个项目的 Python 文件使用 Pyright，可在该目录的 `.wicode/config.json` 中写入 `{"lsp":{"select":{"python":"pyright-langserver"}}}`。程序名从该语言已配置的命令中选，未配置命令时可选内置服务器。要使用项目自己环境中安装的服务器（`.venv`、`node_modules/.bin` 等），可将值写为 `"environment"`。首次启动选中的服务器时，WiCode 会请你确认。名称无法识别时，WiCode 自动改用默认服务器并显示警告。

在「设置 › 插件 › 浏览」中从上游 Winc 获取插件列表。安装时，WiCode 从 GitHub 下载列表指定的提交，校验所选插件的文件，仅安装这个插件。通过列表安装的插件按收录版本检查更新。

手动安装时，在「添加插件」中选择 Git 地址、文件夹或 ZIP 压缩包。仓库中的插件位于 `plugins/<目录>/plugin.json`，可以选择仓库根目录、其中的 `plugins/` 目录或单个插件目录，也支持 GitHub 源码 ZIP。来源包含多个插件时，可选择需要安装的插件。从 Git 地址安装的插件按仓库默认分支检查更新，文件夹和 ZIP 安装通过重新安装新副本更新。

## 项目智能助手

功能清单和 macOS 验收记录见[《WiCode 项目助手》](docs/agent-parity.zh-CN.md)。

打开本机目录后，点击状态栏的智能助手，或按 `⌘⇧A`。在「设置 → AI」添加服务商，填写协议、服务地址和密钥。可在创建前读取模型目录或手动添加模型。点击列表中的服务商进入详情，展开单个模型可配置它的上下文窗口和思考档位。「聊天模型」设置此服务商在对话中使用的模型。在「项目通道」选择服务商后，输入框只显示该服务商的模型。

在主编辑区顶部的标签栏点「+」，可选「新对话」或「对话历史」。分栏后可同时查看会话和代码，也可并排查看两个会话。各会话保留自己的草稿，重开项目会恢复分栏和选中的标签。

在设置中输入的供应商 API 密钥保存在 macOS 钥匙串、Windows 凭据管理器或 Linux Secret Service 中，配置文件记录引用。原有 `apiKey` 配置仍可使用，在设置中重新确认密钥即可迁移。密钥绑定到保存时的服务地址。

思考档位按服务商和模型保存。「默认」让服务端决定。在设置中展开模型可查看上下文窗口和思考能力各自的来源，以及实际可选的档位。手动设置优先。留空后按通道、完整模型 ID 和协议查询服务商目录，缺少信息时使用已知模型规格或旧版偏好。未识别时沿用服务商默认值。兼容网关可在所选模型的「思考能力」里填写覆盖项，例如 `effort: off,low,high,xhigh`（OpenAI）、`adaptive: low,medium,high,max`（Claude 自适应）、`budget: off,low=2048,high=8192`（Claude 手动预算）、`level: minimal,low,medium,high`（Gemini）或 `toggle: off,on`（兼容接口的开关）。

| 想做的事 | 在面板中的操作 |
| --- | --- |
| 解释代码 | 选中编辑器里的代码后提问。输入 `@src/main.rs` 或 `@"界面 截图.png"` 附上项目文件或图片。已发送的本地附件可点击缩略图查看发送时的版本，点「打开项目文件」查看当前版本。Markdown 图片链接显示所引用的项目文件 |
| 发送图片 | 将图片从访达或项目文件树拖入对话，或在输入框按 ⌘V 粘贴截图或复制的图片文件。缩略图右上角可移除。支持 PNG、JPEG、GIF 和 WebP，每条消息最多 4 张，拖放或粘贴每张最多 8 MiB。可以只发图片，重开对话后也可继续追问 |
| 检查界面 | `view_image` 可查看项目图片。安装了 Google Chrome 的 macOS 还能用 `preview_html` 将本地 HTML 渲染为截图。「帮我批准」会自动将常规项目图片和本地预览截图发给当前模型。其他模式需要确认，手动批准的网页可能联网 |
| 使用技能 | 在输入框键入 `/` 查找已安装的技能。用上下键选择，Enter 或 Tab 将技能补进草稿，Esc 收起列表。写完任务后发送，技能应用于这一轮 |
| 保存项目记忆 | 用 `/memory add 内容` 保存笔记，本项目的后续对话和代码审查可引用。用 `/memory` 查看，用 `/memory forget 编号` 删除 |
| 运行项目钩子 | 用 `/hooks before 命令` 或 `/hooks after 命令` 在对话轮次前后各配置一条本地命令。用 `/hooks` 查看，用 `/hooks clear before` 或 `/hooks clear after` 清除 |
| 先规划再动手 | 输入 `/plan 任务`。回答途中可以补充要求或点停止。助手提问时可以点选候选答案、输入自己的答复或跳过。展开历史里的问题可回看答复 |
| 推进长期目标 | 用 `/goal 目标` 或 `/goal --budget 40000 目标` 开始。用 `/goal` 查询，`/goal pause` 暂停，`/goal budget 60000` 调整预算，重开后也可用 `/goal resume` 继续。点击输入框上方的状态查看详情，用 `/goal clear` 清除 |
| 查看长任务进度 | 等待超过 10 秒后，状态行按实际工具和模型事件更新，每 10 秒刷新本轮用时。提示不写入对话，不额外请求模型 |
| 继续长任务 | 单轮最多调用 256 次工具。同一操作连续失败 3 次后再次尝试时暂停。检查结果后可点击「继续此轮」或输入 `/retry` |
| 调整模型等待时间 | 「设置 → AI → 流式回复超时」默认等待 120 秒。每次收到新的模型事件都会重新计时。普通请求默认限时 30 秒。旧配置若只设置了 `ai.timeout`，流式请求仍沿用该总时限，调整「流式回复超时」即可单独设置 |
| 断线后继续 | 无法连接模型服务或服务商返回 HTTP 429 时自动重试一次。点击输入框上方的状态可读完整原因。中断后点「继续此轮」或输入 `/retry`，重开会话也能继续。助手会沿用已保存的工具结果。操作已获批准但缺少结果时，可以填写核对结果，确认未执行可填 `/unapplied` |
| 阅读对话和工具结果 | 提问靠右显示，回复和工具靠左。将鼠标移到消息上可在下方看到复制按钮。成功的工具调用默认折叠成摘要。点摘要查看每次调用，再点调用标题查看参数和结果。运行中和失败的调用直接显示，失败命令还会显示诊断与退出码。代码块可单独折叠、复制和查看全文，也可跨消息拖选复制。项目文件链接可跳到对应行 |
| 阅读 Markdown 回答 | 点击详情标题可展开或收起正文。宽表格支持触控板横滑、Shift 加鼠标滚轮，以及拖动表格下方的滚动条。搜索能展开包含命中词的详情，并把对应的表格列滚到可见位置 |
| 划词与读屏 | 编辑器、预览、终端、对话正文和代码支持拖选，macOS 可对选区查找释义和翻译。辅助功能可浏览编辑器标签、聊天折叠详情、模型与审批菜单、AI 设置、代码和差异正文 |
| 审查改动 | 内置对话写入前可以查看完整差异。`/changes` 列出记录，`/diff 1` 打开第一项，`/undo 1 2` 撤回其中第二个差异块。已打开的文件改在编辑器缓冲区，可自行保存 |
| 查看上下文 | 点击输入框下方的百分比，查看当前项目的服务商、模型、窗口来源和用量。桌面端在缺少窗口值时自动查询该通道的模型目录，只缓存当前模型的窗口。手动值优先，其次使用服务商返回值，再按已知模型规格推断。仍无法识别时，显示默认输入预算 48k。可用 `/context 32768` 为当前通道和模型指定上限，用 `/context auto` 恢复自动识别 |
| 长对话 | 内置引擎按当前模型的窗口为回复和工具定义预留空间。跨轮历史太长时会调用同一模型整理摘要，也可手动输入 `/compact`。原始问答与工具输出保留在历史中 |
| 撤回一轮 | 点击历史提问下方的文件数或输入 `/diff turn` 可预览改动。命令快照涵盖项目索引收录的文件，其他程序同期改动也可能列在预览里。用 `/undo turn 1 3` 选择文件，或用 `/undo turn all` 撤回全部。恢复前会核对选中文件，并保留二进制内容、符号链接和 Unix 权限 |
| 查找对话内容 | 在助手输入框按 `⌘F` 或 `Ctrl+F`，也可输入 `/find 关键词`。搜索栏显示当前匹配与总数。使用箭头或 `F3`、`Shift+F3` 在正文、代码和日志中逐处跳转。命中位置所在的分组和代码块会展开 |
| 继续以前的工作 | 会话菜单可新建、恢复或分叉。`/sessions 关键词` 搜索标题、消息和工具调用，选中结果可跳到命中位置。`/rename 标题` 重命名，`/archive` 归档，`/archived 关键词` 查找并恢复 |
| 修改旧提问 | 将鼠标移到旧提问上，点击下方的分支图标，或用 `/fork 2` 选中第二条提问。新对话把该提问放回输入框，编辑后按 Enter 发送。分支沿用当前文件版本，工作树对话会复制到独立工作树。原对话可从会话菜单恢复 |
| 并行处理任务 | WiCode 运行期间，切换项目或关闭原窗口后任务会继续。从任一窗口输入 `/tasks` 可按标题或项目筛选，待审批的任务排在前面。选择任务会回到原项目的对话。退出 WiCode 时会中断正在执行的回合，并保存各项目的历史 |
| 隔离文件改动 | 在本地 Git 项目输入 `/worktree`，从当前已保存的文件（含未忽略的新文件）创建独立工作树对话。`/worktree HEAD` 或 `/worktree 分支名` 从已提交的版本开始。`/fork` 为工作树对话创建独立副本 |
| 将工作树改动带回项目 | `/worktree diff` 预览，`/worktree apply` 将改动写回本地文件，保留本地暂存区。受影响的文件有冲突时会给出提示。`/worktree open` 在新窗口打开工作树 |
| 管理工作树 | `/worktree new 分支 [版本]` 创建命名分支。新建工作树复制项目文件夹内符合 `git.worktreeCopy` 的忽略文件。`/worktree archive` 将工作树移入同级隐藏目录并保留分支、暂存区和文件。`/worktree restore` 恢复到原路径 |
| 移动当前对话 | 在操作菜单点「在工作树继续当前对话」，或输入 `/handoff worktree`，用 `/handoff local` 返回。WiCode 重用已有工作树，在两个目录间传递项目内已保存的改动，并保留各自的分支和暂存区。首次创建时复制项目内的暂存内容 |
| 审查代码 | 用 `/review` 审查未提交改动，`/review branch main` 比较基准分支，`/review commit SHA` 检查指定提交，或用 `/review custom 要求` 指定关注点。发现可引用改动版本中其他受跟踪文件的相关源码。可打开代码位置或保存的片段、标记已处理和备注。点「重新审查」按同一范围复查，点「复核此项」核对单个发现 |
| 评论差异行 | 在 Git 差异、Agent 保存的单文件差异，或 `/diff turn` 的新增和删除行上右键选择「给 Agent 留评论」。用输入框上方的待发送列表或 `/comments` 修改草稿。下一条消息携带文件、行号和审阅片段，发出后可在历史提问下展开 |
| 指导子任务 | 输入 `/subagents` 查找当前对话的子任务。展开运行中的卡片可补充要求或停止，追加要求在子任务下次请求模型时送达。可在只读标签打开保存的历史。默认最多同时运行 4 个子任务，可调整为 1–8 个。只读子任务可以读取未保存的缓冲区 |
| 审阅子任务改动 | 在本地 Git 项目的桌面对话中，可以让子任务到独立工作树修改代码。批准后，子任务可编辑该工作树并运行禁网命令。完成后展开卡片，点「审阅补丁」，查看后回到对话点「应用补丁」。应用前会核对补丁版本与文件冲突，保留目标暂存区 |
| 选择审批模式 | 输入框下方可选「请求批准」「帮我批准」「完全访问权限」。「操作 → 项目权限」和 `/permissions` 另有只读、工作区写入禁网、工作区写入联网预设。被拦截的工具卡收起时仍显示原因 |
| 检索网页 | 输入 `/web 检索词`。在「设置 → AI → 网页检索工具」填入已配置的 MCP 工具（如 `docs/search`），各模型都可使用。批准查询后，回答会附可点击的来源。未配置工具时，可使用兼容的 Responses 服务商提供的托管检索 |
| 使用外部工具 | `/mcp` 查看服务和工具，`/mcp config` 打开用户配置，`/mcp login 服务名` 和 `/mcp logout 服务名` 管理已配置服务的授权 |
| 读取和订阅资源 | 用 `/mcp resources` 浏览目录，点击模板的「填写参数」，或输入 `/mcp template 服务名 URI模板 JSON参数`。`/mcp follow 服务名 URI` 在当前会话持续接收并保存资源更新，可在其他标签继续工作。重开应用后可从历史卡片重新订阅 |

命令失败时，收起的工具卡优先显示诊断和可用的退出码。展开后从日志末尾开始看。超过保存上限的输出同时保留开头和结尾，中间显示省略提示。

在输入框按 Tab 或 Shift+Tab 进入历史区，用 Enter 或空格操作当前控件。Page Up、Page Down、Home、End 可以浏览更早或更晚的消息。打开代码后可切回顶部的会话标签，再按 F6 聚焦历史，按 Esc 返回输入框。

文件工具在项目内读写。macOS 上，WiCode 用系统沙箱将受限命令的写入范围限定在工作区和本次命令的临时目录。`/terminal` 在集成终端打开当前项目。

钩子沿用项目命令的审批规则。前置钩子成功后才请求模型，输出摘录会附在请求里。后置钩子在该轮成功后执行。只读轮次跳过钩子。续跑沿用该轮的原始钩子命令，并复用已记录的结果。

**设置 → AI → 规划与协作**

- **任务规划**可选关闭、自动或始终规划。自动模式按本次请求的步骤、文件数量、涉及模块和范围判断，并忽略引用、代码围栏和工具返回。改一个按钮颜色或查看单个文件通常直接执行，跨文件修改和验证会先列计划。输入 `/plan 任务` 可单独做只读规划。
- **子 Agent 调度**默认为自动。在本地项目中，识别为复杂且有独立探索价值的任务会先并行探索和规划。例如“重构商城的前端、后端和数据库”会在前置任务成功后分模块准备改动，由主模型整合和执行。关闭规划后跳过规划角色。积极并行会处理多步骤任务，手动模式只在你明确要求时开放派发，关闭则禁用子任务。项目或技能明确禁止子 Agent 时始终遵守该限制。
- **最大并行数**默认 4，可设为 1–8。设为 1 时依次运行，每轮最多启动 8 个子任务。**自动审查改动**默认开启，复杂任务在自动协作中写入文件后会安排一次独立审查。**子任务重试次数**默认 1，可设为 0–3，仅用于连接失败和服务限流。
- 任务计划和协作过程默认折叠，点击展开可查看分工与进度。失败和需要确认的操作会单独显示。自动派发的子任务只读，独立写入仍需批准工作树并审阅补丁。每个子任务都会产生模型请求和用量。可在本次请求中说“不要使用子 Agent”。

在「设置 → AI → 服务商 → 子 Agent 模型」选择默认子模型，或分别为代码探索、方案规划、编码实现、代码审查选择模型。未单独设置的角色沿用默认子模型，未设置默认子模型时沿用聊天模型。候选列表只包含该服务商的模型，各自使用自己的思考档位和上下文窗口。也可以在对应服务商下写入 `"agentRoles": {"explore": "fast-model", "review": "review-model"}`。告诉助手「让探索子任务定位实现，再让审查子任务检查改动」，即可按角色分工。自定义角色也可在配置中添加。

图片在本地随会话保存，发送时交给当前模型。对话压缩时，预算允许会保留最近一组图片。模型目录明确标注不支持图片时，请在含图片的会话中切换到支持图片的模型。目录未声明时可以尝试发送，是否接受由服务商决定。

审批模式按项目保存，从下一轮生效。「请求批准」逐次确认编辑和命令。「完全访问权限」让命令使用当前用户的文件与网络权限。只读和工作区写入预设会阻止申请额外权限。

**「帮我批准」如何判断**

- 常规项目编辑由本地规则处理。在 macOS 上，工具路径查询、版本检查和可完整识别的只读命令也能直接执行，例如 `command -v curl` 和 `cat src/main.rs | head -5`。只读命令不能写入项目。
- 常规项目图片和本地 HTML 的截图会随工具结果发送给当前模型。自动预览使用临时 Chrome 配置和模拟钥匙串，只提供本项目的网页资源。依赖外部网站的内容可能无法显示。隐藏配置、敏感名称和链接文件不会自动发送。
- 在 macOS 上，当前通道的模型会单独评审脚本和受支持的依赖下载。评审可包含完整命令、相对工作目录、超时、本轮创建的相关文件名、直接调用的小型项目脚本或依赖声明。评审不附带会话历史或其他工具的输出，可能产生额外的 token 费用。
- 只有明确判为低风险的操作才会静默执行。普通脚本在禁网沙盒内运行。下载走单独的联网沙盒，使用临时用户目录。支持常规 npm 和 pnpm 项目安装、pip 下载 wheel 或安装到项目内的新目录、用 curl 或 wget 从指定公共源下载到新文件。用 curl 单独查询依赖的 HTTP 状态码也可评审。安装时禁用生命周期脚本。全局安装、自定义源、上传和下载后直接执行仍需确认。
- `.preview` 中新建的预览脚本等文件可在本轮继续编辑。仅当文件由本轮文件工具新建、身份与内容未变时，才允许在 macOS 上直接清理单个指定文件。递归删除、敏感操作、额外权限和风险不明的操作仍需确认。
- 拒绝命令、查看图片或预览页面后，在你补充指令前，本轮相同请求不会重复询问。评审不可用或回复无效时，命令不会执行，工具卡会说明原因。

命令行默认允许只读操作。用 `--interactive` 逐项确认项目权限允许的写入和命令。

命令行与桌面共享项目记忆及钩子配置。把 `'/memory'` 或 `'/hooks'` 作为提问参数传入即可查看。

```sh
wicode --agent --cwd . --json "说明项目的入口"
wicode --agent --interactive --cwd . "修复选定模块并运行测试"
```

用 `--save` 保存命令行会话。`--json` 会先输出包含会话 ID 的 `session` 事件。可以按项目列出会话、接着提问，或省略新提问以恢复中断的一轮。

```sh
wicode --agent --cwd . --save --json "检查错误处理"
wicode --agent --cwd . --sessions
wicode --agent --cwd . --resume SESSION_ID "继续检查调用方"
wicode --agent --cwd . --resume SESSION_ID --interactive
```

会话按项目和工作区保存。续跑会复用该轮已记录的工具结果，并应用当前项目审批权限。如果操作已经批准但缺少结果，核对实际影响后用 `--resume SESSION_ID --outcome '核对结果'` 继续。确认操作从未执行时可以填 `/unapplied`。

助手累加模型报告的用量，估算值标记为 `≈`。达到预算后会在下一次工具或模型请求前暂停。桌面对话和用 `--save` 保存的命令行会话都可以保留目标。用 `--resume SESSION_ID '/goal'` 查看，再用 `/goal budget 60000` 调整预算或用 `/goal resume` 继续。`--json` 会输出 `goal` 事件。

### MCP 配置

把 `mcpServers` 加入 WiCode 用户配置的 `ai` 对象，用 `/mcp reload` 重新发现工具。每次调用前都可以查看服务、工具名和参数，再选择是否允许。展开已完成的卡片可查看和复制参数及输出。计划、审查、只读项目和无人值守命令行不开放 MCP 调用。

`/web` 的 `ai.webSearch` 可填写 `服务名/工具名`。工具接收字符串 `query`，可返回包含 `url`、`title`、`snippet` 的 `structuredContent.results`、等效的 JSON 文本或 HTTP 资源链接。命令行用 `--interactive` 批准检索。

在内置对话中用 `/mcp resources [服务名]` 浏览资源和 URI 模板。展开列表后可以点击资源名称读取，也可以填好模板参数，再用 `/mcp read 服务名 URI` 读取完整地址。文本结果可在只读标签中打开，也可从卡片附到下条消息。附件使用保存的快照，重开对话后仍可发送。这两个命令也可通过 `wicode --agent` 单独运行。

服务支持资源订阅时，可点资源旁边的「等待更新」，或输入 `/mcp watch 服务名 URI`。WiCode 收到第一次匹配的更新后会读取并保存新快照。等待期间可点击停止。

工具或资源请求 MCP 表单时，可逐项填写并在提交前核对。点「拒绝」可拒绝请求，点「取消」可退出填写。需要浏览器操作时，卡片会显示请求服务和目标站点，打开前可查看完整地址。展开历史卡片可回看请求和处理结果。用 `wicode --agent --interactive` 时，在一行输入填写后的 JSON 对象即可提交。

展开 MCP 工具或资源卡片可预览图片和音频附件。点击图片可在编辑器中查看原图，音频用系统默认应用播放。重开或分叉后可继续查看已保存的附件。

```json
{
  "ai": {
    "mcpServers": {
      "local-index": { "command": "example-mcp", "args": ["--stdio"] },
      "issue-tracker": { "url": "https://mcp.example.com/mcp", "timeout": 30 }
    }
  }
}
```

`projects` 接受绝对目录，用于限定可用项目。`enabled` 设为 `false` 可停用服务。stdio 服务以当前用户的系统权限从工作目录启动，可用 `envVars` 指定额外继承的环境变量。Streamable HTTP 服务用 `bearerTokenEnvVar` 或 `envHttpHeaders` 引用环境变量中的凭据。OAuth 通过系统凭据库存取令牌，支持动态注册或用户提供的公共 `oauthClientId`。服务有特殊权限要求时可设置 `oauthScopes`。[MCP 授权规范](https://modelcontextprotocol.io/specification/2025-11-25/basic/authorization)

## 安装

从 [GitHub Releases](https://github.com/lscho/wicode/releases/latest) 下载 WiCode。自 [v0.0.2](https://github.com/lscho/wicode/releases/tag/v0.0.2) 起，三个平台均提供 x64 和 ARM64 两种架构。

| 系统 | 如何选择 |
| --- | --- |
| macOS | 选择 DMG。Apple Silicon 选 `arm64`，Intel 选 `x64` |
| Windows | 当前用户安装选 EXE，所有用户安装选 MSI，便携版选 ZIP |
| Linux | AppImage 支持应用内更新。也可按发行版选 DEB、RPM 或 Arch 包 |

Windows 版 v0.0.2 没有 Authenticode 签名，安装时系统可能提示发布者未知。可用发布页的 `SHA256SUMS` 核对下载文件。

### macOS

已安装 v0.0.1 的用户可以从 WiCode 菜单检查更新。使用过早期开发版时，请先手动安装正式版。

也可以在 `main` 分支本地构建。

```bash
cargo xtask app   # target/release/bundle/WiCode.app
cargo xtask dmg   # target/release/ 中的 WiCode 安装映像
```

WiCode 将设置、最近打开记录、窗口状态和会话保存在 `~/Library/Application Support/wicode`，首次启动也不会从 Winc 导入。早期版本已经复制到 WiCode 的记录会保留，之后两边分别更新。

项目设置和运行命令分别使用 `.wicode/config.json` 和 `.wicode/run.json`。WiCode 可以打开 `.winc-project`，增删目录时不会回写原文件。要保存更改，请另存为 `.wicode-project`。项目和用户技能放在 `.wicode/skills` 或通用的 `.agents/skills` 下，用户级指令放在 `~/.wicode/AGENTS.md`。

WiCode 仅访问自己的钥匙串服务。如果旧配置引用了只存于 Winc 钥匙串的 AI 密钥，请在 WiCode 的服务商设置中重新保存。

## 命令行

```bash
wicode .                  # 打开当前目录
wicode -a .               # 将当前目录添加到当前窗口
wicode file.rs:12:5       # 打开文件并跳到指定的行和列
wicode file.rs 12 5       # 行列号也可分开写，与已有文件或目录同名时优先按路径打开
wicode --wait file        # 等标签页关闭后再退出，例如作为 Git 的编辑器
cargo build 2>&1 | wicode -   # 读取标准输入
```

macOS 上在菜单栏选择「WiCode → 安装 wicode 命令…」，或在命令面板中运行「Shell 命令：安装 wicode 命令」。

macOS 上的应用由系统启动，不继承 shell 的环境变量；需要保留时使用 `wicode --new-instance`。

## 从源代码构建

需要 Rust 1.99.1，`rust-toolchain.toml` 会自动选用工具链。

```bash
cargo run --release                 # 构建并运行
cargo run --release -- <路径>        # 打开文件或目录
```

版本同步、签名配置和发布流程见[发布说明](release/README.md)。

## 开发

### 同步 Winc 上游

WiCode 保留 Winc 的 Git 历史，在 `main` 分支维护 Agent。从 `lscho/wicode` 新克隆后，先添加一次 `upstream`。

```bash
git remote add upstream https://github.com/DEEIX-AI/Winc.git
```

在工作区干净时合并上游 `dev` 的更新。

```bash
git switch main
git fetch upstream
git merge upstream/dev
cargo test --workspace --locked
git push origin main
```

合并时保留 WiCode 的 `VERSION`，按上游实际插件接口核对 `crates/winc-version/src/lib.rs` 里的 `PLUGIN_API_VERSION`。如果上游的大型编辑器重构会覆盖 Agent 或品牌隔离，应先在临时分支按模块审阅，使用保留 WiCode 内容的合并提交记录上游父提交，再逐项吸收兼容改动。WiCode `0.0.8` 已记录上游 `dev` 的 `6dc07308ef55905d4193e691301fa8e791aa0e20`，并完成本地验证。在 `main` 已包含的提交上推送 `vX.Y.Z` 标签，即可触发 [macOS、Windows 和 Linux 打包、签名与发布](docs/macos-release.zh-CN.md)。

### 构建与测试

```bash
cargo xtask test                    # 在 macOS 和 Linux 上只测和 HEAD 相比改动涉及的 crate
cargo xtask test --all              # 在 macOS 和 Linux 上测试整个 workspace
cargo clippy --workspace --all-targets -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps
cargo xtask bench                   # 测启动、内存、滚动，对照性能预算
```

在 Windows 上，运行 `cargo test --workspace --locked --no-fail-fast` 测试整个 workspace。

界面由 Rust 编写，窗口用 winit，渲染由 [CPUI](https://github.com/DEEIX-AI/cpui) 的渲染层 `cpui-render` 在 CPU 上完成。

代码按 crate 分层：

| crate | 职责 |
| --- | --- |
| `winc-core` | 文本、编辑、撤销、差异等与界面无关的基础 |
| `winc-syntax` | 语法高亮：内置 `limn` 语法与运行时混合 DFA 语言定义 |
| `winc-search` | 项目搜索、`.gitignore` 与 `files.exclude` 过滤、后台搜索工作线程 |
| `winc-lsp` | 语言服务器协议客户端、服务生命周期与协议类型 |
| `winc-editor` | 文档、文件树、Git、格式化等编辑器逻辑 |
| `winc-emoji` | Emoji 元数据与查找表 |
| `winc-vim` | Vim 模式的无界面部分：按键记法、命令表、命令的解析与求值 |
| `winc-backend` | 文件系统的访问入口，区分本机路径与远端主机上的路径 |
| `winc-server` | 运行在远端主机上的服务进程，经 SSH 为本机执行文件操作 |
| `winc-watch` | 在文件所在的机器上监视目录（WSL 发行版内、远端主机上） |
| `winc-preview` | 图片、SVG、Markdown、PDF、Word 文档、表格预览 |
| `winc-typeset` | Markdown 预览的排版 |
| `winc-pty` | 终端仿真和伪终端的辅助进程 |
| `winc-config` | 配置和状态文件 |
| `winc-i18n` | 界面文案（Fluent 语言包） |
| `winc-version` | 产品版本号，取自 `VERSION` 文件 |
| `winc-app` | 应用本体：窗口、事件、各个界面 |
| `winc` | `wicode` 可执行文件的入口，只调用 `winc-app` |
| `xtask` | 开发自动化：测试、基准、打包 |

## 许可证

WiCode 以 [GNU General Public License v3.0 or later](LICENSE)（GPL-3.0-or-later）授权。上游 Winc 在 0.2.0 之前的版本以 Apache License 2.0 授权。另见 [NOTICE](NOTICE)。
