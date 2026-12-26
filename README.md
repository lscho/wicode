<p align="center">
  <img src="./crates/winc-app/assets/icon.svg" alt="WiCode" width="128" />
</p>

<h1 align="center">WiCode</h1>

<p align="center">
  A lighter, faster, more comfortable desktop editor.
</p>

<p align="center">
  English | <a href="./README.zh-CN.md">简体中文</a>
</p>

<p align="center">
  <a href="./LICENSE"><img alt="License" src="https://img.shields.io/badge/License-GPL--3.0--or--later-blue" /></a>
  <a href="https://github.com/DEEIX-AI/cpui"><img alt="Built with CPUI" src="https://img.shields.io/badge/Built%20with-CPUI-6e40c9" /></a>
  <img alt="Rust" src="https://img.shields.io/badge/Rust-2024-b7410e" />
  <img alt="macOS, Windows and Linux" src="https://img.shields.io/badge/Platforms-macOS%20%7C%20Windows%20%7C%20Linux-555" />
</p>

## Overview

WiCode is a desktop editor with a local coding agent, based on [Winc](https://github.com/DEEIX-AI/Winc) and built with Rust and [CPUI](https://github.com/DEEIX-AI/cpui).

The benchmark figures below are upstream Winc measurements on macOS.

| Measure | Result |
| --- | --- |
| Cold start to first frame | 95 ms |
| Memory with a 100 MB file open | 35 MB |
| Opening a 3.9 GB file with 41 million lines | 154 ms |
| Keystroke to frame | 1.0 ms |
| Frame time while scrolling | 0.6 ms |

Measured on macOS; results vary with hardware and system load.

## Features

| Area | Capabilities |
| --- | --- |
| Editing | Multiple cursors, find and replace, split panes, native input methods, smooth scrolling in gigabyte-sized files, interactive color picker, and a Vim mode that also works in previews, the file tree, and Git logs |
| Syntax | Highlighting for common programming, markup, data, and configuration languages, with lightweight go-to-definition and find usages that need no language server |
| LSP | Language Server Protocol support with completions, hover, diagnostics, inlay hints, go-to-definition, find references, rename, and code actions, using built-in or project-selected servers |
| Formatting | Whole-file formatting through rustfmt, Prettier, Black, Ruff, gofmt, and other external tools |
| Preview | Live-editable Markdown with outline, math, and Mermaid diagrams, plus images, SVG, PDF and LaTeX (macOS and Windows, and PDF on Linux with poppler-utils), Word documents, and spreadsheets, with the source one click away |
| Git | Multi-repository support, worktrees, side-by-side diffs with word-level highlights, all uncommitted changes in one tab, staging area or checkbox commits, hunk staging, push, commit graph with branch tree and working-tree comparison, and blame |
| Project | A file tree, quick open, and project search that follows `.gitignore` and `files.exclude`, in the sidebar or a dialog, with results as a list or a tree |
| Terminal | An integrated terminal with split panes, tab groups, independent light/dark theme, and automatic project Python environments; save run configurations in `.wicode/run.json`, or run the current Python or shell script in the terminal |
| Remote | SSH remote: edit, search, format, use Git, and open terminals in folders on Linux, macOS and Windows hosts; on Windows, open folders in WSL distributions |
| Plugins | Extensible plugin system for custom commands, themes, languages, and language servers |
| Interface | Built-in light and dark themes, custom themes from JSON files, and a complete interface in English, Simplified Chinese, and Traditional Chinese |
| Modules | Git, the terminal, SSH remote, LSP, and plugins can each be turned off; the start page sets up appearance, theme, language, and modules on first launch |
| Updates | In-app updates require a configured release channel and signing key. Local builds have no update channel by default. |

On touchscreens, tap to press buttons and place the caret, double-tap to select a word, swipe to scroll, drag scrollbars and dividers, and hold for 500 ms to open the context menu. On Windows, the title bar and window edges also respond to touch, with the same snapping as the mouse.

Image, SVG, and PDF previews zoom with Ctrl (⌘ on macOS) and the wheel, a pinch, or Ctrl/⌘ with `+`, `-`, and `0`, keeping the point under the pointer in place. Scroll or drag to pan, and double-click to fit the window again.

To use Pyright for Python in one project, put `{"lsp":{"select":{"python":"pyright-langserver"}}}` in that folder’s `.wicode/config.json`. Choose a program name from the language’s configured commands, or from its built-in servers if no commands are configured. To use the server installed in the project’s own environment (`.venv`, `node_modules/.bin`, and similar), use `"environment"` as the value. WiCode asks for confirmation before starting the selected server. If the name isn’t recognised, WiCode falls back to the default server and shows a warning.

Open **Settings › Plugins › Browse** to get the upstream Winc plugin list. WiCode downloads the listed commit from GitHub, verifies the selected plugin’s files, and installs only that plugin. Updates follow the versions in the list.

For manual installation, choose **Add Plugin** and select a Git URL, a folder or a ZIP archive. A repository keeps its plugins in `plugins/<directory>/plugin.json`. You can select the repository, its `plugins/` folder or an individual plugin folder. GitHub source ZIPs are also supported. When a source contains several plugins, choose which ones to install. Plugins installed from a Git URL check for updates on the repository’s default branch. Folder and ZIP installations are updated by installing a new copy.

## Project agent

The project agent’s features and macOS validation are documented in the [WiCode project agent report (Chinese)](docs/agent-parity.zh-CN.md).

Open a local folder, then use the agent button in the status bar or press `Cmd+Shift+A` on macOS. Under **Settings → AI**, add a provider and enter its protocol, address, and credentials. You can fetch its catalog or add model IDs before creating the provider. Open a provider from the list, then expand a model to edit its context window and thinking options. **Chat Model** selects which model the provider uses in chats. **Project Channel** selects the provider available in the current project.

Use **+ → New chat** or **+ → Chat history** in the top editor tabs. Split the editor to view a chat beside a file or another chat. Each chat keeps its draft, and reopening the project restores the split and its selected tabs.

API keys entered in Settings are bound to the service URL and saved in macOS Keychain, Windows Credential Manager, or Linux Secret Service. The config stores a reference. Existing `apiKey` entries still work. Confirm an existing key in Settings to migrate it.

Thinking preferences are saved per provider and model. **Default** follows the server’s behavior. Expand a model to see where its context window and thinking levels came from. Manual values take priority. WiCode checks the channel catalog for the full model ID and protocol, then uses known model specifications or previous preferences. Unknown models keep the provider default. For compatible gateways, set the selected model’s **Thinking Capabilities** to a profile such as `effort: off,low,high,xhigh` for OpenAI, `adaptive: low,medium,high,max` for Claude adaptive thinking, `budget: off,low=2048,high=8192` for Claude manual budgets, `level: minimal,low,medium,high` for Gemini, or `toggle: off,on` for compatible endpoints with a boolean switch.

| Task | In the agent panel |
| --- | --- |
| Follow long turns | After 10 seconds, the status line reflects tool and model events and updates elapsed time every 10 seconds. It adds no messages or model requests |
| Resume a paused turn | A turn allows up to 256 tool calls. Repeating the same failed operation after three consecutive failures pauses the turn. Check the results and use `/retry` to continue |
| Explain code | Select code in the editor, or attach a workspace file or image with `@src/main.rs` or `@"screen shot.png"`. Sent local attachments keep the submitted image in chat. Click the thumbnail for a read-only preview, or choose **Open project file** for the current version. Markdown image links show the referenced project file |
| Send images | Drop images from the file manager or project tree into the chat, or paste a screenshot or copied image files into the composer. Click the corner × to remove a thumbnail. Attach up to four PNG, JPEG, GIF or WebP images per message, up to 8 MiB each for drops and pastes. You can send images without text and ask follow-up questions after reopening the chat |
| Inspect a layout | Use `view_image` for a project image or `preview_html` for a saved HTML page on macOS with Google Chrome. **Approve for me** automatically shares ordinary project images and local screenshots with the current model. Other modes ask first. Manually approved pages may access the network |
| Use a skill | Type `/` in the compose field to find installed skills. Use the arrows to choose and Enter or Tab to insert a skill in the draft. Esc dismisses the list. Add your task and send it to use the skill for that turn |
| Save project guidance | Use `/memory add NOTE` to save a note for future chats and code reviews in this project. Use `/memory` to see notes and `/memory forget ID` to remove one |
| Run a project hook | Use `/hooks before COMMAND` or `/hooks after COMMAND` to configure one local command at each boundary. Use `/hooks` to view the commands and `/hooks clear before` or `/hooks clear after` to remove one |
| Plan first | Type `/plan` followed by the task. Send additional instructions during a turn or use Stop. When the agent asks a question, select a suggested answer, type your own, or skip it. Expand the question in history to see your reply |
| Pursue a goal | Start with `/goal objective` or `/goal --budget 40000 objective`. Use `/goal` to check it, `/goal pause` to pause, `/goal budget 60000` to update the budget, and `/goal resume` to continue after reopening. Click the status above the input for details. Use `/goal clear` to remove it |
| Adjust model timeouts | **Settings → AI → Stream idle timeout** defaults to 120 seconds between model events. Non-streaming requests default to 30 seconds. If you previously set only `ai.timeout`, streams keep that total limit until you set a separate idle timeout. |
| Continue after a disconnect | The chat retries once on a connection failure or HTTP 429. Click the status for details. To resume an interrupted turn, click **Continue turn** or use `/retry`. The agent reuses recorded tool results. If an approved operation has no result, enter the observed outcome or use `/unapplied` if it never ran |
| Read replies and tool output | Prompts appear on the right, replies and tools on the left. Hover over a message to reveal the copy button below it. Successful tool calls appear collapsed in summaries. Expand a summary to see each call, then expand a call for its arguments and output. Running and failed calls remain visible. Click a code heading to fold it. Drag across messages to select text or use **View full text** to open a saved block in the editor. Project file links open the referenced line |
| Read formatted answers | Click a Markdown details summary to expand or collapse it. For wide tables, scroll sideways, use Shift + mouse wheel, or drag the bar beneath the table. Searching the chat reveals matches inside a collapsed section or an offscreen column |
| Look up selected text and use a screen reader | Select words in replies, code blocks, the editor, preview, or terminal to use macOS lookup and translation. macOS accessibility exposes editor tabs, expandable chat history, composer menus, approvals, AI settings, and text from the editor and diff viewer |
| Review edits | Inspect the full diff before approving a built-in edit. Use `/changes` to list edits, `/diff 1` to open the first, and `/undo 1 2` to revert its second hunk. Open files are edited in the buffer for you to save |
| Check context usage | Click the percentage below the prompt to see the active project provider, model, window source, and usage. When a limit is missing, the desktop app queries that provider’s catalog and caches the window for the selected model only. A manual override takes priority, followed by the provider’s limit and then a known model specification. If the window is unknown, the indicator uses a default 48k input budget. Set a limit for this provider and model with `/context 32768` or restore automatic detection with `/context auto` |
| Long chats | The built-in engine reserves space for tools and output using the selected model’s window. Earlier exchanges are summarized by the selected model when the request outgrows its budget. Use `/compact` to request a summary yourself. The original messages and tool output stay in the visible history |
| Undo a turn | Click a prompt’s file count or use `/diff turn`. The snapshot covers files included in the project index. It can include edits from other programs and tracks saves made separately in WiCode. Use `/undo turn 1 3` to select file numbers or `/undo turn all` for the full set. Undo checks selected files before applying and preserves binary content, symlinks, and Unix permissions |
| Find in a chat | Press `Cmd+F` or `Ctrl+F` in the agent input, or type `/find text`. The search bar shows the current match and the total. Use the arrows or `F3` and `Shift+F3` to visit each occurrence in prose, code and logs. The matching group and code block open at the selected text |
| Continue a chat | Use the chat menu to start, reopen, or fork. Search titles, messages, and tool calls with `/sessions text`. Select a match to jump to it. Use `/rename title` to rename, `/archive` to archive, and `/archived text` to find and restore |
| Edit an earlier prompt | Hover over a prompt and click the branch icon below it or type `/fork 2` to select the second prompt. The new chat opens with that prompt ready to edit and send. It uses the current files. A worktree chat gets its own checkout. The source chat stays available in the chat menu |
| Run tasks in parallel | Tasks continue across project switches and window closures while WiCode is running. Use `/tasks` in any window to return to the original chat, or filter by title or project. Pending approvals appear first. Quitting WiCode interrupts active turns and saves their project histories |
| Guide delegated tasks | Use `/subagents` to find child tasks. Expand a running card to add guidance or stop the child. The child reads guidance on its next model request. Its saved history opens in a read-only tab. The default is four concurrent children, adjustable from 1 to 8. Read-only children can inspect unsaved buffers |
| Review a child’s edits | In a desktop chat in a local Git project, ask the agent to delegate an edit in its own worktree. Approval lets that child edit the isolated checkout and run network-disabled workspace commands. Expand the finished card to **Review patch**, then return to the chat to **Apply patch**. WiCode checks that the reviewed patch still matches and preserves the destination’s Git index |
| Isolate file changes | In a local Git project, `/worktree` starts a chat in a detached checkout with the project's saved working files and non-ignored new files. Use `/worktree HEAD` or a branch name to start at a commit. Forking a worktree chat gives the fork its own checkout |
| Bring changes back | Use `/worktree diff` to preview and `/worktree apply` to update the local working files. WiCode preserves staged changes and reports conflicts on the affected paths. Use `/worktree open` to open the checkout in a separate window |
| Manage a worktree | Use `/worktree new BRANCH [REVISION]` to create a branch. New worktrees copy ignored files matching `git.worktreeCopy` within the project folder. `/worktree archive` moves the checkout to a hidden sibling directory with its branch, index and files. `/worktree restore` returns it to its original path |
| Move the current chat | Choose **Continue this chat in a worktree** or enter `/handoff worktree`. Use `/handoff local` to return. WiCode reuses the associated checkout and transfers saved project files. Each checkout keeps its branch and index. On first creation WiCode copies the project’s staged state |
| Review code | Use `/review` for uncommitted changes, `/review branch main` for a base branch, `/review commit SHA` for a commit, or `/review custom instructions` for specific criteria. Findings can cite related tracked source from the reviewed version. Open a cited line or saved excerpt, mark a finding addressed, or leave a note. Choose **Review again** for the same scope or **Recheck finding** for a single finding |
| Comment on a changed line | Right-click in a Git diff, a saved per-file Agent diff, or an added or deleted line in `/diff turn`. Choose **Comment for Agent**. Edit drafts in the pending comments area or with `/comments`. Your next message sends the file, line, and saved excerpt. Expand the comments on the sent message to see them again |
| Set approval mode | Use the control below the composer to choose **Ask for approval**, **Approve for me**, or **Full access**. Use **Actions → Project permissions** or `/permissions` for read-only and workspace write presets. Blocked tool cards show the reason while collapsed |
| Search the web | Enter `/web query`. To share a search tool across all model providers, set **Settings → AI → Web search tool** to a configured MCP tool such as `docs/search`. Approve the query to get clickable sources with the answer. Without a configured tool, a compatible Responses provider can run hosted search |
| Use external tools | Use `/mcp` for available services, `/mcp config` to open settings, and `/mcp login SERVER` or `/mcp logout SERVER` to manage authorizations for a configured service |
| Read and follow resources | Browse with `/mcp resources` and choose **Fill in parameters** for templates, or enter `/mcp template SERVER TEMPLATE JSON`. Use `/mcp follow SERVER URI` to save resource updates in the current chat while working in another tab. Reopen an earlier subscription from its history card |

From the composer, press Tab or Shift+Tab to enter the visible history controls. Use Enter or Space to activate a control and Page Up, Page Down, Home, or End to move through the chat. Switch back to the chat tab after opening code. Use F6 to focus the history and Esc to return to the composer.

File tools read and edit the project. On macOS, WiCode applies system command isolation to workspace-scoped commands. `/terminal` opens the local project in the integrated terminal.

Hooks use the project's command approval rules. A before hook must succeed for the model request to start, and an excerpt of its output is included in the request. An after hook runs following a successful turn. Read-only turns skip hooks. Retrying an interrupted turn keeps its original hook commands and reuses recorded results.

**Settings → AI → Planning and collaboration**

- **Task planning** offers Off, Auto and Always. Auto uses the steps, file count, scope and modules in the current request, while ignoring quotes, fenced code and tool output. A color change or single-file read usually runs directly. Cross-file changes with verification start a checklist. Use `/plan task` for an explicit read-only plan.
- **Subagent scheduling** defaults to Auto. For complex local tasks with independent work to explore, exploration and planning start together. For example, “Refactor the storefront frontend, backend and database” can then split into module assignments. The parent integrates the proposals and makes the changes. Turning planning off skips the planning role. Eager also includes multi-step tasks. Manual enables delegation on explicit request. Off disables it. Project or skill instructions that prohibit subagents always remain in force.
- **Parallel subagents** defaults to 4. Choose 1–8, with 1 for sequential processing and up to 8 children per turn. Independent review is on by default for complex, automatically delegated tasks that change files. Subagent retries default to 1. Choose 0–3 for connection failures and rate limits.
- Expand the collapsed checklist and progress group to see assignments and results. Failures and approval requests stay visible. Automatic assignments are read-only. Writable child tasks require worktree approval and patch review. Children make additional model requests and consume tokens. To opt out for a turn, include “no subagents” in your request.

In **Settings → AI**, open the provider and choose a default child model under **Subagent Models**. You can override it for exploration, planning, implementation and review. Each role inherits the default child model, which follows the chat model unless configured. Model choices stay within this provider and use their own thinking settings and context windows. For example, ask the agent to delegate exploration and review separately. You can also configure `"agentRoles": {"explore": "fast-model", "review": "review-model"}` or add custom role names on the provider.

Images stay with the local chat and go to the selected model when you send a message. Compaction keeps the latest image set when it fits the budget. If the provider explicitly lists a model as text-only, switch to an image-capable model to continue an image conversation. If the catalog omits this capability, the provider decides whether to accept the request.

The project saves the approval mode for the next turn. **Ask for approval** prompts before edits and commands. **Full access** runs commands with the current user's file and network permissions. The read-only and workspace write presets block requests for broader access.

**How Approve for me works**

- Local rules handle routine project edits. On macOS they also handle tool lookups, version checks and recognized read-only commands such as `command -v curl` and `cat src/main.rs | head -5`. Read-only checks cannot write to the project.
- Automatic HTML previews run with a disposable Chrome profile and mock keychain. The preview serves local project assets only. Remote content may be missing. Hidden configuration, sensitive names and linked files are excluded from automatic sharing.
- On macOS the current provider and model review scripts and supported dependency downloads in a separate request. The reviewer can receive the command, relative working directory, timeout, names of relevant files created this turn, small directly invoked project scripts and dependency declarations. It receives no conversation history or unrelated tool output. The provider may charge for this request.
- Only explicit low-risk decisions run silently. Scripts run offline. Dependency downloads use a separate network-enabled sandbox with a temporary home. Supported operations include routine npm and pnpm project installs, pip wheel downloads and installs to a new project directory, and curl or wget downloads from selected public sources to a new file. A separate curl HTTP status check can also go through review. Install hooks are disabled. Global installs, custom registries, uploads and download-and-execute pipelines require confirmation.
- New preview scripts and similar files under `.preview` can be edited again in the same turn. On macOS, cleanup can remove one named file created by the file tools this turn only if its identity and contents still match. Recursive deletion, sensitive operations, broader permissions and uncertain risks still require confirmation.
- If you decline a command, image inspection or page preview, WiCode suppresses identical requests for the rest of the turn until you give a new instruction. An unavailable reviewer or invalid response blocks execution and shows a reason on the tool card.

Run a read-only agent with `wicode --agent --cwd . --json "Explain the entry point"`. Add `--interactive` to review edits and commands allowed by the project preset.

The CLI shares project notes and hook settings with the desktop app. Pass a quoted command such as `'/memory'` or `'/hooks'` as the prompt to inspect them.

Use `--save` to keep a CLI chat. With `--json`, the `session` event provides the ID. List the project's chats, append a new prompt, or omit the prompt to retry an interrupted turn.

```sh
wicode --agent --cwd . --save --json "Inspect the error handling"
wicode --agent --cwd . --sessions
wicode --agent --cwd . --resume SESSION_ID "Check the callers too"
wicode --agent --cwd . --resume SESSION_ID --interactive
```

Saved chats belong to a project and its workspace. Retrying a turn reuses its recorded tool results and applies the current project permissions. If an approved operation has no recorded result, verify its effect and use `--resume SESSION_ID --outcome 'observed result'`. Enter `/unapplied` if the operation never ran.

The agent sums reported token usage and marks estimates with `≈`. At the next tool or model boundary after reaching the budget, it pauses. Desktop chats and saved CLI chats retain goals. Use `--resume SESSION_ID '/goal'` to check progress, `/goal budget 60000` to adjust the budget, or `/goal resume` to continue. The CLI emits `goal` events with `--json`.

### MCP configuration

Add `mcpServers` to the `ai` object in WiCode’s user configuration. `/mcp reload` rereads the available tools. Each call shows its service, tool name, and arguments before you approve it. Expand a completed call to view and copy its arguments or output. Plan and review turns, read-only projects, and unattended CLI turns exclude MCP calls.

For `/web`, the optional `ai.webSearch` setting names a tool in the form `server/tool`. The tool accepts a string `query` and can return `structuredContent.results` with `url`, `title`, and `snippet`, equivalent JSON text, or HTTP resource links. The CLI uses `--interactive` to approve the search.

In a built-in chat, `/mcp resources [server]` lists resources and URI templates. Expand the list and select a resource to read it. Fill in a template and run `/mcp read SERVER URI` to read the resulting address. A text result can be opened in a read-only editor tab or attached from the tool card to your next message. The attachment uses the saved snapshot, including after reopening the chat. Both commands also work as explicit `wicode --agent` requests.

When a service advertises resource subscriptions, choose **Wait for update** next to a resource or enter `/mcp watch SERVER URI`. WiCode waits for the first matching change, then saves a fresh snapshot in the chat. Use Stop to end the subscription early.

When a tool or resource requests an MCP form, fill in the fields and review the values before submitting. Use **Decline** to refuse the request or **Cancel** to dismiss the form. For a browser step, the card shows the requesting server and destination, and you can inspect the full address before opening it. Expand the history card to see the original request and outcome. With `wicode --agent --interactive`, enter the completed form as a JSON object on one line.

Expand an MCP tool or resource card to see image previews and audio attachments. Open an image at full size in the editor or play audio in the system’s default app. The saved media stays available when you reopen or fork the chat.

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

Use `projects` with absolute project paths to restrict a service, or set `enabled` to `false` to disable it. A stdio service starts in the workspace with normal OS permissions. `envVars` adds named environment variables to its process. For Streamable HTTP, `bearerTokenEnvVar` and `envHttpHeaders` read credentials from named environment variables. OAuth uses the system credential store and supports dynamic registration or a configured public `oauthClientId`. Set `oauthScopes` when your service requires specific scopes. [MCP authorization](https://modelcontextprotocol.io/specification/2025-11-25/basic/authorization)

## Installation

Download WiCode from [GitHub Releases](https://github.com/lscho/wicode/releases/latest). Starting with [v0.0.2](https://github.com/lscho/wicode/releases/tag/v0.0.2), x64 and ARM64 builds are available for all three platforms.

| Platform | Which package to choose |
| --- | --- |
| macOS | Choose the `arm64` DMG for Apple Silicon or `x64` for Intel |
| Windows | Choose EXE for the current user, MSI for all users, or ZIP for a portable copy |
| Linux | AppImage supports in-app updates. DEB, RPM and Arch packages are also available |

Windows may show an unknown publisher warning because v0.0.2 ships without an Authenticode signature. Use the release's `SHA256SUMS` to check your download.

### macOS

If you have v0.0.1, check for updates from the WiCode menu. If you used an earlier development build, install a stable release manually first.

To build locally from `main`, run

```bash
cargo xtask app   # target/release/bundle/WiCode.app
cargo xtask dmg   # WiCode disk image in target/release/
```

WiCode keeps settings, recent items, window state, and chats in `~/Library/Application Support/wicode`. First launch starts with a separate profile. Records copied by earlier releases stay in WiCode. The two apps update their histories independently.

Project settings and run commands live in `.wicode/config.json` and `.wicode/run.json`. WiCode opens `.winc-project` files without writing folder changes back to them. Use Save Project As to save changes in a `.wicode-project` file. Place project and user skills in `.wicode/skills` or the shared `.agents/skills` directory. Put user instructions in `~/.wicode/AGENTS.md`.

WiCode uses its own Keychain services. If an older profile references an AI key stored only in Winc’s Keychain service, save the key again in WiCode’s provider settings.

## Command Line

```bash
wicode .                  # open the current folder
wicode -a .               # add the current folder to the current window
wicode file.rs:12:5       # open a file at a line and column
wicode file.rs 12 5       # line and column as separate arguments (existing paths take priority)
wicode --wait file        # wait until the tab closes, for example as the Git editor
cargo build 2>&1 | wicode -   # read standard input
```

On macOS, choose **WiCode → Install wicode Command…** in the menu bar or run **Shell Command: Install wicode Command** from the command palette.

On macOS the app is launched by the system and does not inherit the environment of your shell. Run `wicode --new-instance` to keep it.

## Building from Source

WiCode builds with Rust 1.99.1; `rust-toolchain.toml` selects the toolchain automatically.

```bash
cargo run --release                 # build and run
cargo run --release -- <path>       # open a file or folder
```

For versioning, signing configuration and release workflows, see [Release tooling](release/README.md).

## Development

### Sync with upstream Winc

WiCode keeps Winc's Git history and develops the agent on `main`. In a clone of `lscho/wicode`, register `upstream` once.

```bash
git remote add upstream https://github.com/DEEIX-AI/Winc.git
```

Merge updates from Winc's `dev` branch on a clean working tree.

```bash
git switch main
git fetch upstream
git merge upstream/dev
cargo test --workspace --locked
git push origin main
```

Keep the WiCode release number in `VERSION` when merging. Review `PLUGIN_API_VERSION` in `crates/winc-version/src/lib.rs` against the upstream plugin API. If a large upstream editor refactor would overwrite Agent or brand isolation, review it module by module in a temporary branch, record the upstream parent with a WiCode-preserving merge commit, then absorb compatible changes separately. WiCode `0.0.8` records upstream `dev` at `6dc07308ef55905d4193e691301fa8e791aa0e20` and has passed local validation. A stable `vX.Y.Z` tag on a commit in `main` triggers the [macOS, Windows and Linux release workflow](.github/workflows/wicode-macos.yml). [Signing and updates](docs/macos-release.zh-CN.md)

### Build and test

```bash
cargo xtask test                    # test the crates changed since HEAD on macOS and Linux
cargo xtask test --all              # test the whole workspace on macOS and Linux
cargo clippy --workspace --all-targets -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps
cargo xtask bench                   # measure startup, memory, and scrolling against budgets
```

On Windows, use `cargo test --workspace --locked --no-fail-fast` to test the whole workspace.

The interface is written in Rust. Windows come from winit, and rendering is done on the CPU by [CPUI](https://github.com/DEEIX-AI/cpui)'s renderer, `cpui-render`. On macOS, frames are written directly to an IOSurface.

The workspace is split into crates by responsibility:

| Crate | Responsibility |
| --- | --- |
| `winc-core` | Text, editing, undo, and diffing, independent of the interface |
| `winc-syntax` | Syntax highlighting: built-in `limn` grammars and runtime hybrid-DFA language definitions |
| `winc-search` | Project search, `.gitignore` and `files.exclude` filtering, and background search workers |
| `winc-lsp` | Language Server Protocol client, server lifecycle, and protocol types |
| `winc-editor` | Editor logic: documents, file tree, Git, and formatting |
| `winc-emoji` | Emoji metadata and lookup tables |
| `winc-vim` | Vim mode without the interface: key notation, the command table, parsing, and evaluation |
| `winc-backend` | File system access for local paths and for paths on remote hosts |
| `winc-server` | The server process that runs on a remote host and serves file operations over SSH |
| `winc-watch` | Watches folders on the machine that holds them (WSL distributions, remote hosts) |
| `winc-preview` | Previews for images, SVG, Markdown, PDF, Word documents, and spreadsheets |
| `winc-typeset` | Layout for the Markdown preview |
| `winc-pty` | Terminal emulation and the pseudo-terminal helper process |
| `winc-config` | Configuration and state files |
| `winc-i18n` | Interface strings (Fluent bundles) |
| `winc-version` | The product version, read from the `VERSION` file |
| `winc-app` | The application: windows, events, and views |
| `winc` | The `wicode` executable, which calls into `winc-app` |
| `xtask` | Development automation: tests, benchmarks, and packaging |

## License

WiCode is licensed under the [GNU General Public License, version 3](LICENSE) or (at your option) any later version. Upstream Winc versions before 0.2.0 were released under the Apache License, Version 2.0. See [NOTICE](NOTICE).
