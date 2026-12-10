<p align="center">
  <img src="./crates/winc-app/assets/icon.svg" alt="winc" width="128" />
</p>

<h1 align="center">Winc</h1>

<p align="center">
  更轻、更快、更顺手的桌面编辑器。
</p>

<p align="center">
  <a href="./README.md">English</a> | 简体中文
</p>

<p align="center">
  <a href="https://winc.si"><img alt="Website" src="https://img.shields.io/badge/Website-winc.si-black" /></a>
  <a href="https://winc.si/zh-cn/sponsor"><img alt="Sponsor" src="https://img.shields.io/badge/Sponsor-%E2%9D%A4-ea4aaa" /></a>
  <a href="./LICENSE"><img alt="License" src="https://img.shields.io/badge/License-GPL--3.0--or--later-blue" /></a>
  <a href="https://github.com/DEEIX-AI/cpui"><img alt="Built with CPUI" src="https://img.shields.io/badge/Built%20with-CPUI-6e40c9" /></a>
  <img alt="Rust" src="https://img.shields.io/badge/Rust-2024-b7410e" />
  <img alt="Platforms" src="https://img.shields.io/badge/Platforms-macOS%20%7C%20Linux%20%7C%20Windows-555" />
</p>

<p align="center">
  <a href="https://winc.si/zh-cn/downloads"><img alt="下载 Winc" src="./.github/assets/download-zh.svg" /></a>
</p>

## 概述

winc 是以 Rust 和自研界面库 [CPUI](https://github.com/DEEIX-AI/cpui) 构建的桌面编辑器：约 0.1 秒启动，打开大文件也保持轻量，每一次输入和滚动都即时响应。

Winc 读作 /wɪŋk/，同 wink（眨眼）。

一次眨眼约 100–400 毫秒，Winc 从冷启动到首帧显示只需 95 毫秒：眨眼之间，工作区已经就绪。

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
| 编辑 | 多光标、查找替换、拆分窗格、系统输入法、GB 级文件中流畅滚动，以及可用于预览、文件树和 Git 日志的 Vim 模式 |
| 语法 | 常见编程语言、标记语言、数据和配置格式的高亮，以及不依赖语言服务器的跳转定义和查找用法 |
| 格式化 | 调用 rustfmt、Prettier、Black、Ruff、gofmt 等外部工具格式化整个文件 |
| 预览 | Markdown（含公式和 Mermaid 图）、图片、SVG、PDF 和 LaTeX（macOS 和 Windows；Linux 上预览 PDF 需安装 poppler-utils）、Word 文档、表格，随时切回源代码 |
| Git | 并排差异（词级高亮）、在一个标签页中查看全部未提交的更改、按块暂存、按行勾选提交、推送、提交图、逐行追溯 |
| 项目 | 文件树、快速打开、遵循 `.gitignore` 的项目搜索，可在侧栏或对话框中使用，结果以列表或树形显示 |
| 终端 | 内置终端，支持拆分窗格和标签页组，自动加载项目内的 Python 虚拟环境；在 `.winc/run.json` 中保存运行配置，或在终端中直接运行当前的 Python、shell 脚本 |
| 远程 | SSH 远程：在 Linux、macOS 和 Windows 主机的目录中编辑、搜索、格式化、使用 Git 和终端；Windows 上可打开 WSL 发行版中的目录 |
| 界面 | 十六套内置的浅色和深色主题，支持用 JSON 文件自定义主题，完整的英文和简体中文界面 |
| 模块 | Git、终端和 SSH 远程均可单独关闭；首次启动时在开始页设置外观、主题、语言和模块 |
| 更新 | 三个平台都有签名的应用内更新，更新后可在应用内查看更新日志 |

触摸屏上可点按按钮和定位光标、双击选词、滑动滚动、拖动滚动条和分隔条，长按 500 毫秒打开右键菜单。Windows 上的标题栏和窗口边缘也支持触摸操作，吸附效果与鼠标一致。

图片、SVG 和 PDF 预览可按住 Ctrl（macOS 为 ⌘）滚动、双指捏合，或按 Ctrl/⌘ 加 `+`、`-`、`0` 缩放，鼠标所指的位置保持不动。放大后滚动或拖动查看，双击恢复适应窗口。

## 项目智能助手

功能清单和 macOS 验收记录见[《WiCode 项目助手》](docs/agent-parity.zh-CN.md)。

打开本机目录后，点击状态栏的智能助手，或按 `⌘⇧A`。在「设置 → AI」添加服务商，填写协议、服务地址和密钥。可在创建前读取模型目录或手动添加模型。点击列表中的服务商进入详情，展开单个模型可配置它的上下文窗口和思考档位。「聊天模型」设置此服务商在对话中使用的模型。在「项目通道」选择服务商后，输入框只显示该服务商的模型。

在主编辑区顶部的标签栏点「+」，可选「新对话」或「对话历史」。分栏后可同时查看会话和代码，也可并排查看两个会话。各会话保留自己的草稿，重开项目会恢复分栏和选中的标签。

在设置中输入的供应商 API 密钥保存在 macOS 钥匙串、Windows 凭据管理器或 Linux Secret Service 中，配置文件记录引用。原有 `apiKey` 配置仍可使用，在设置中重新确认密钥即可迁移。密钥绑定到保存时的服务地址。

思考档位按服务商和模型保存。「默认」让服务端决定。Winc 优先使用服务商返回的能力，并识别常见模型的档位。兼容网关可在所选模型的「思考能力」里填写覆盖项，例如 `effort: off,low,high,xhigh`（OpenAI）、`adaptive: low,medium,high,max`（Claude 自适应）、`budget: off,low=2048,high=8192`（Claude 手动预算）、`level: minimal,low,medium,high`（Gemini）或 `toggle: off,on`（兼容接口的开关）。

| 想做的事 | 在面板中的操作 |
| --- | --- |
| 解释代码 | 选中编辑器里的代码后提问。输入 `@src/main.rs` 或 `@"界面 截图.png"` 附上项目文件或图片。已发送的本地附件可点击缩略图查看发送时的版本，点「打开项目文件」查看当前版本。Markdown 图片链接显示所引用的项目文件 |
| 使用技能 | 在输入框键入 `/` 查找已安装的技能。用上下键选择，Enter 或 Tab 将技能补进草稿，Esc 收起列表。写完任务后发送，技能应用于这一轮 |
| 保存项目记忆 | 用 `/memory add 内容` 保存笔记，本项目的后续对话和代码审查可引用。用 `/memory` 查看，用 `/memory forget 编号` 删除 |
| 运行项目钩子 | 用 `/hooks before 命令` 或 `/hooks after 命令` 在对话轮次前后各配置一条本地命令。用 `/hooks` 查看，用 `/hooks clear before` 或 `/hooks clear after` 清除 |
| 先规划再动手 | 输入 `/plan 任务`。回答途中可以补充要求或点停止。助手提问时可以点选候选答案、输入自己的答复或跳过。展开历史里的问题可回看答复 |
| 推进长期目标 | 用 `/goal 目标` 或 `/goal --budget 40000 目标` 开始。用 `/goal` 查询，`/goal pause` 暂停，`/goal budget 60000` 调整预算，重开后也可用 `/goal resume` 继续。点击输入框上方的状态查看详情，用 `/goal clear` 清除 |
| 断线后继续 | 无法连接模型服务时会自动再连一次。点击输入框上方的状态可读完整原因。中断后点「继续此轮」或输入 `/retry`，重开会话也能继续。助手会沿用已保存的工具结果。操作已获批准但缺少结果时，可以填写核对结果，确认未执行可填 `/unapplied` |
| 阅读对话和工具结果 | 成功的工具调用默认折叠成摘要。点摘要查看每次调用，再点调用标题查看参数和结果。运行中和失败的调用直接显示，失败命令还会显示诊断与退出码。代码块可单独折叠、复制和查看全文，也可跨消息拖选复制。项目文件链接可跳到对应行 |
| 阅读 Markdown 回答 | 点击详情标题可展开或收起正文。宽表格支持触控板横滑、Shift 加鼠标滚轮，以及拖动表格下方的滚动条。搜索能展开包含命中词的详情，并把对应的表格列滚到可见位置 |
| 划词与读屏 | 编辑器、预览、终端、对话正文和代码支持拖选，macOS 可对选区查找释义和翻译。辅助功能可浏览编辑器标签、聊天折叠详情、模型与审批菜单、AI 设置、代码和差异正文 |
| 审查改动 | 内置对话写入前可以查看完整差异。`/changes` 列出记录，`/diff 1` 打开第一项，`/undo 1 2` 撤回其中第二个差异块。已打开的文件改在编辑器缓冲区，可自行保存 |
| 长对话 | 内置引擎按当前模型的窗口为回复和工具定义预留空间。获取模型列表时会读取服务公开的窗口大小，也可用 `/context 32768` 为当前供应商的这个模型指定上限，`/context auto` 恢复自动识别。跨轮历史太长时会调用同一模型整理摘要，也可手动输入 `/compact`。原始问答与工具输出保留在历史中 |
| 撤回一轮 | 点击历史提问右侧的文件数或输入 `/diff turn` 可预览改动。命令快照涵盖项目索引收录的文件，其他程序同期改动也可能列在预览里。用 `/undo turn 1 3` 选择文件，或用 `/undo turn all` 撤回全部。恢复前会核对选中文件，并保留二进制内容、符号链接和 Unix 权限 |
| 查找对话内容 | 在助手输入框按 `⌘F` 或 `Ctrl+F`，也可输入 `/find 关键词`。搜索栏显示当前匹配与总数。使用箭头或 `F3`、`Shift+F3` 在正文、代码和日志中逐处跳转。命中位置所在的分组和代码块会展开 |
| 继续以前的工作 | 会话菜单可新建、恢复或分叉。`/sessions 关键词` 搜索标题、消息和工具调用，选中结果可跳到命中位置。`/rename 标题` 重命名，`/archive` 归档，`/archived 关键词` 查找并恢复 |
| 修改旧提问 | 点击旧提问右上角的分支图标，或用 `/fork 2` 选中第二条提问。新对话把该提问放回输入框，编辑后按 Enter 发送。分支沿用当前文件版本，工作树对话会复制到独立工作树。原对话可从会话菜单恢复 |
| 并行处理任务 | Winc 运行期间，切换项目或关闭原窗口后任务会继续。从任一窗口输入 `/tasks` 可按标题或项目筛选，待审批的任务排在前面。选择任务会回到原项目的对话。退出 Winc 时会中断正在执行的回合，并保存各项目的历史 |
| 隔离文件改动 | 在本地 Git 项目输入 `/worktree`，从当前已保存的文件（含未忽略的新文件）创建独立工作树对话。`/worktree HEAD` 或 `/worktree 分支名` 从已提交的版本开始。`/fork` 为工作树对话创建独立副本 |
| 将工作树改动带回项目 | `/worktree diff` 预览，`/worktree apply` 将改动写回本地文件，保留本地暂存区。受影响的文件有冲突时会给出提示。`/worktree open` 在新窗口打开工作树 |
| 管理工作树 | `/worktree new 分支 [版本]` 创建命名分支。新建工作树复制项目文件夹内符合 `git.worktreeCopy` 的忽略文件。`/worktree archive` 将工作树移入同级隐藏目录并保留分支、暂存区和文件。`/worktree restore` 恢复到原路径 |
| 移动当前对话 | 在操作菜单点「在工作树继续当前对话」，或输入 `/handoff worktree`，用 `/handoff local` 返回。WiCode 重用已有工作树，在两个目录间传递项目内已保存的改动，并保留各自的分支和暂存区。首次创建时复制项目内的暂存内容 |
| 审查代码 | 用 `/review` 审查未提交改动，`/review branch main` 比较基准分支，`/review commit SHA` 检查指定提交，或用 `/review custom 要求` 指定关注点。发现可引用改动版本中其他受跟踪文件的相关源码。可打开代码位置或保存的片段、标记已处理和备注。点「重新审查」按同一范围复查，点「复核此项」核对单个发现 |
| 评论差异行 | 在 Git 差异、Agent 保存的单文件差异，或 `/diff turn` 的新增和删除行上右键选择「给 Agent 留评论」。用输入框上方的待发送列表或 `/comments` 修改草稿。下一条消息携带文件、行号和审阅片段，发出后可在历史提问下展开 |
| 指导子任务 | 输入 `/subagents` 查找当前对话的子任务。展开运行中的卡片可补充要求或停止，追加要求在子任务下次请求模型时送达。可在只读标签打开保存的历史。最多同时运行四个子任务，只读子任务可以读取未保存的缓冲区 |
| 审阅子任务改动 | 在本地 Git 项目的桌面对话中，可以让子任务到独立工作树修改代码。批准后，子任务可编辑该工作树并运行禁网命令。完成后展开卡片，点「审阅补丁」，查看后回到对话点「应用补丁」。应用前会核对补丁版本与文件冲突，保留目标暂存区 |
| 选择审批模式 | 输入框下方可选「请求批准」「帮我批准」「完全访问权限」。「操作 → 项目权限」和 `/permissions` 另有只读、工作区写入禁网、工作区写入联网预设。被拦截的工具卡收起时仍显示原因 |
| 检索网页 | 输入 `/web 检索词`。在「设置 → AI → 网页检索工具」填入已配置的 MCP 工具（如 `docs/search`），各模型都可使用。批准查询后，回答会附可点击的来源。未配置工具时，可使用兼容的 Responses 服务商提供的托管检索 |
| 使用外部工具 | `/mcp` 查看服务和工具，`/mcp config` 打开用户配置，`/mcp login 服务名` 和 `/mcp logout 服务名` 管理已配置服务的授权 |
| 读取和订阅资源 | 用 `/mcp resources` 浏览目录，点击模板的「填写参数」，或输入 `/mcp template 服务名 URI模板 JSON参数`。`/mcp follow 服务名 URI` 在当前会话持续接收并保存资源更新，可在其他标签继续工作。重开应用后可从历史卡片重新订阅 |

命令失败时，收起的工具卡优先显示诊断和可用的退出码。展开后从日志末尾开始看。超过保存上限的输出同时保留开头和结尾，中间显示省略提示。

在输入框按 Tab 或 Shift+Tab 进入历史区，用 Enter 或空格操作当前控件。Page Up、Page Down、Home、End 可以浏览更早或更晚的消息。打开代码后可切回顶部的会话标签，再按 F6 聚焦历史，按 Esc 返回输入框。

文件工具在项目内读写。macOS 上，WiCode 用系统沙箱将受限命令的写入范围限定在工作区和本次命令的临时目录。`/terminal` 在集成终端打开当前项目。

钩子沿用项目命令的审批规则。前置钩子成功后才请求模型，输出摘录会附在请求里。后置钩子在该轮成功后执行。只读轮次跳过钩子。续跑沿用该轮的原始钩子命令，并复用已记录的结果。

在 `ai.providers` 对应服务商下配置 `"agentRoles": {"审查": "review-model"}`，即可为子任务角色指定模型。模型须来自当前项目通道，并沿用该模型自己的思考和上下文设置。

审批模式按项目保存，从下一轮生效。「请求批准」确认编辑和命令，额外权限单独标明。「帮我批准」自动放行常规工作区编辑，敏感编辑和命令由你确认。「完全访问权限」让命令使用当前用户的文件与网络权限。`/permissions` 中的只读和工作区写入预设会阻止申请额外权限。

命令行默认允许只读操作。用 `--interactive` 逐项确认项目权限允许的写入和命令。

命令行与桌面共享项目记忆及钩子配置。把 `'/memory'` 或 `'/hooks'` 作为提问参数传入即可查看。

```sh
winc --agent --cwd . --json "说明项目的入口"
winc --agent --interactive --cwd . "修复选定模块并运行测试"
```

用 `--save` 保存命令行会话。`--json` 会先输出包含会话 ID 的 `session` 事件。可以按项目列出会话、接着提问，或省略新提问以恢复中断的一轮。

```sh
winc --agent --cwd . --save --json "检查错误处理"
winc --agent --cwd . --sessions
winc --agent --cwd . --resume SESSION_ID "继续检查调用方"
winc --agent --cwd . --resume SESSION_ID --interactive
```

会话按项目和工作区保存。续跑会复用该轮已记录的工具结果，并应用当前项目审批权限。如果操作已经批准但缺少结果，核对实际影响后用 `--resume SESSION_ID --outcome '核对结果'` 继续。确认操作从未执行时可以填 `/unapplied`。

助手累加模型报告的用量，估算值标记为 `≈`。达到预算后会在下一次工具或模型请求前暂停。桌面对话和用 `--save` 保存的命令行会话都可以保留目标。用 `--resume SESSION_ID '/goal'` 查看，再用 `/goal budget 60000` 调整预算或用 `/goal resume` 继续。`--json` 会输出 `goal` 事件。

### MCP 配置

把 `mcpServers` 加入 Winc 用户配置的 `ai` 对象，用 `/mcp reload` 重新发现工具。每次调用前都可以查看服务、工具名和参数，再选择是否允许。展开已完成的卡片可查看和复制参数及输出。计划、审查、只读项目和无人值守命令行不开放 MCP 调用。

`/web` 的 `ai.webSearch` 可填写 `服务名/工具名`。工具接收字符串 `query`，可返回包含 `url`、`title`、`snippet` 的 `structuredContent.results`、等效的 JSON 文本或 HTTP 资源链接。命令行用 `--interactive` 批准检索。

在内置对话中用 `/mcp resources [服务名]` 浏览资源和 URI 模板。展开列表后可以点击资源名称读取，也可以填好模板参数，再用 `/mcp read 服务名 URI` 读取完整地址。文本结果可在只读标签中打开，也可从卡片附到下条消息。附件使用保存的快照，重开对话后仍可发送。这两个命令也可通过 `winc --agent` 单独运行。

服务支持资源订阅时，可点资源旁边的「等待更新」，或输入 `/mcp watch 服务名 URI`。Winc 收到第一次匹配的更新后会读取并保存新快照。等待期间可点击停止。

工具或资源请求 MCP 表单时，可逐项填写并在提交前核对。点「拒绝」可拒绝请求，点「取消」可退出填写。需要浏览器操作时，卡片会显示请求服务和目标站点，打开前可查看完整地址。展开历史卡片可回看请求和处理结果。用 `winc --agent --interactive` 时，在一行输入填写后的 JSON 对象即可提交。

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

## 平台

| 平台 | 要求 | 安装包 |
| --- | --- | --- |
| macOS | macOS 11 及以上，Apple 芯片或 Intel | 磁盘映像、Homebrew |
| Linux | x86_64 或 ARM64，glibc 2.28 及以上，X11 或 Wayland | AppImage、deb、rpm、Arch 软件源 |
| Windows | Windows 10 1809 及以上，x86_64 或 ARM64 | NSIS、MSI、便携 ZIP、winget、Scoop |

可从 [winc.si](https://winc.si/zh-cn/downloads) 下载，所有版本见 [GitHub Releases](https://github.com/DEEIX-AI/Winc/releases)。winc 主要在 macOS 上开发和测试。

macOS 上也可以通过 Homebrew 安装，安装的版本在应用内更新。

```sh
brew install --cask winc
```

Windows 上也可以通过 winget 或 Scoop 安装。winget 安装的版本在应用内更新，Scoop 安装的版本用 `scoop update winc` 更新。

```powershell
winget install DEEIX-AI.Winc
scoop bucket add extras; scoop install extras/winc
```

在 Arch Linux 及 CachyOS、Omarchy 等基于 Arch 的发行版（x86_64）上，可从官方软件源安装 winc，之后随 `sudo pacman -Syu` 更新。

```bash
sudo pacman -S winc
```

也可以改用 winc 的签名软件源，它同时提供 Arch Linux ARM（aarch64）的包。以下命令添加该软件源并排在其他软件源之前，使 pacman 从中安装和更新 winc；已添加过的再运行一次即可调整顺序。

```bash
curl --proto '=https' --tlsv1.2 -fLO https://winc.si/releases/arch/install-arch.sh && sudo bash install-arch.sh
```

便携 ZIP 把设置和状态保存在 `winc.exe` 旁边的 `data` 目录中，没有该目录时保存在用户目录中。

## 命令行

```bash
winc .                  # 打开当前目录
winc -a .               # 将当前目录添加到当前窗口
winc file.rs:12:5       # 打开文件并跳到指定的行和列
winc --wait file        # 等标签页关闭后再退出，例如作为 Git 的编辑器
cargo build 2>&1 | winc -   # 读取标准输入
```

Homebrew、Windows 安装包、winget、Scoop，以及 deb、rpm 和 Arch 包会把 `winc` 加入 `PATH`，便携 ZIP 不会。macOS 上在菜单栏选择「Winc → 安装 winc 命令…」，或在命令面板中运行「Shell 命令：安装 winc 命令」；AppImage 请使用命令面板。

macOS 上的应用由系统启动，不继承 shell 的环境变量；需要保留时使用 `winc --new-instance`。

## 从源代码构建

需要 Rust 1.99.1，`rust-toolchain.toml` 会自动选用工具链。

```bash
cargo run --release                 # 构建并运行
cargo run --release -- <路径>        # 打开文件或目录
```

版本同步、签名配置和发布流程见[发布说明](release/README.md)。

## 开发

### 同步 Winc 上游

WiCode 保留 Winc 的 Git 历史，在 `wicode-agent` 分支维护 Agent。从 `lscho/wicode` 新克隆后，先添加一次 `upstream`。

```bash
git remote add upstream https://github.com/DEEIX-AI/Winc.git
```

在工作区干净时合并上游 `dev` 的更新。

```bash
git switch wicode-agent
git fetch upstream
git merge upstream/dev
cargo test --workspace --locked
git push origin wicode-agent
```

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
| `winc-syntax` | 语法高亮：语言定义在构建前编译成 DFA 查找表 |
| `winc-editor` | 文档、文件树、查找、Git、格式化等编辑器逻辑 |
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
| `winc` | 可执行文件的入口，只调用 `winc-app` |
| `xtask` | 开发自动化：测试、基准、打包 |

## 参与贡献

欢迎贡献。提交合并请求前请阅读 [CONTRIBUTING.md](.github/CONTRIBUTING.md)，合并请求请提到 `dev` 分支。所有贡献者都要签署[贡献者许可协议](.github/CLA.md)，并遵守[行为准则](.github/CODE_OF_CONDUCT.md)。报告安全漏洞见 [SECURITY.md](.github/SECURITY.md)。

## 赞助

Winc 免费开源，感谢每一位赞助者。您的支持将持续投入 Winc 的开发与维护。

- **个人**：爱发电按月支持，或微信扫码赞赏
- **企业**：接受赞助与合作，来信请注明来意
- **基础设施**：提供 CI 运行器、服务器等资源

个人赞助请前往官方页面 [winc.si/sponsor](https://winc.si/sponsor)，或：

<details>
<summary>爱发电与微信赞赏码</summary>
<br>

爱发电：[afdian.com/a/chenyme](https://afdian.com/a/chenyme)

<img src="https://winc.si/sponsor/wechat.jpg" alt="微信赞赏码" width="220">

</details>

企业与基础设施赞助请联系 [support@deeix.com](mailto:support@deeix.com) 或 [chenyme03@gmail.com](mailto:chenyme03@gmail.com)。

希望列入赞助者名单？请发邮件至 [support@deeix.com](mailto:support@deeix.com)，注明昵称，可附想说的话。

## 联系我们

- 网站：[winc.si](https://winc.si)
- 邮箱：[support@deeix.com](mailto:support@deeix.com)
- Telegram：[t.me/deeix_chat](https://t.me/deeix_chat)
- QQ 群：260867503
- X：[@DEEIX_AI](https://x.com/DEEIX_AI)

<img src="./.github/assets/qq-group.jpg" alt="QQ 群 260867503 的二维码" width="200" />

## 友情链接

- [CPUI](https://github.com/DEEIX-AI/cpui)
- [Rust](https://www.rust-lang.org)
- [DEEIX AI](https://deeix.com)
- [LINUX DO](https://linux.do)

## 许可证

winc 以 [GNU General Public License v3.0 or later](LICENSE)（GPL-3.0-or-later）授权；0.2.0 之前的版本以 Apache License 2.0 授权。另见 [NOTICE](NOTICE)。
