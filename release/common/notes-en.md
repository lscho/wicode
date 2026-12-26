## 0.0.8 · 2026-12-27

- Recorded the latest Winc `dev` commit `6dc07308ef55905d4193e691301fa8e791aa0e20` while preserving WiCode Agent behavior, isolated settings, and release tooling.
- Continued automatic planning and subagent scheduling by task complexity, role-specific models, collapsed progress, image context, visual inspection, and risk-aware approval.
- Updated the upstream synchronization and validation notes. The application version and `v0.0.8` tag are aligned.

## 0.0.7 · 2026-12-24

- Choose when to plan and delegate in Settings → AI → Planning and collaboration. By default, simple requests run directly, multi-step tasks get a checklist, and complex tasks start a team.
- Exploration and planning can run in parallel. For large development tasks, read-only subagents can propose changes by module for the parent to integrate. Each role can use a different model from the current provider.
- Set the concurrency limit from 1 to 8, with 4 as the default. Dependent tasks wait for their prerequisites and skip execution if a prerequisite fails or is cancelled. Retry counts for connection failures and rate limits are configurable.
- Complex tasks with automatic collaboration now get an independent review after file changes by default. Expand the collapsed plan and activity groups to see assignments and progress. Failures and approval requests stay visible.

## 0.0.6 · 2026-12-21

- The experimental debugger can generate configurations for C, C++ and Rust projects. Enable the Problems panel in language service settings to see errors and warnings grouped by file.
- Move tabs between open windows, hover over image paths to preview them, and configure OpenType features separately for the editor and terminal.
- Copy or export Find in Files results. Quick Open and project search now include linked directories. Agent scans and undo snapshots skip symbolic links.
- Restore an individual file from Git history and search worktrees by name or branch from the status bar.
- Configure proxy use independently for Git and AI. Agent chat, context summaries and command risk reviews follow the AI proxy setting.
- Improved auto-save and window resizing performance. The Windows updater now waits for locked files and reports installation failures.

## 0.0.5 · 2026-12-20

- In Approve for me mode, the agent shares ordinary project images with the current model without prompting. Sensitive or linked files still require confirmation.
- On Macs with Google Chrome, the agent can automatically preview local HTML and share screenshots. Automatic previews support JavaScript modules and load only local project assets.
- On macOS, the current model reviews scripts and public dependency downloads in a separate request. Low-risk scripts run silently in an offline sandbox.
- Approved npm, pnpm, pip and public asset downloads run in a separate network-enabled sandbox with install scripts disabled. Risky or uncertain actions still require confirmation.

## 0.0.4 · 2026-12-20

- On macOS, Approve for me recognizes more read-only commands locally, including `cat src/main.rs | head -5`. These checks skip the full project snapshot.
- If you decline a command, image inspection or page preview, Approve for me skips repeat requests for the rest of the turn until you give a new instruction.
- On macOS, if model review times out or returns an invalid decision, WiCode blocks the command and explains why on the tool card.
- On macOS, the agent can clean up a single unchanged file it created under `.preview` with the file tools during the current turn. Removing existing files or entire directories still requires approval.
- Fixed a Chrome keychain prompt that could interrupt HTML previews on macOS. If the browser fails, WiCode stops launching previews for the rest of the turn.

## 0.0.3 · 2026-12-20

- Drop images into a chat or paste screenshots. Images stay with drafts and conversations so you can ask follow-up questions after reopening a chat.
- Open your provider in Settings → AI → Providers. Under Subagent Models, choose different models from that provider for exploration, planning, implementation and review.
- The agent can read files in parallel, search projects with regular expressions and check for conflicting changes before applying batches of edits.
- With your approval, models that support images can inspect project images. On Macs with Google Chrome installed, they can also preview rendered local HTML pages.
- Approve for me now runs low-risk actions quietly. When a directory listing succeeds but a subsequent read fails in the same command, WiCode reports the two outcomes separately.

## 0.0.2 · 2026-12-19

- WiCode now ships for macOS, Windows and Linux, with ARM64 and x64 builds for each platform.
- Windows users can choose an EXE installer, an MSI or a portable ZIP. This release has no Authenticode signature, so Windows may show an unknown publisher warning.
- Linux users can choose AppImage, DEB, RPM or an Arch package. AppImage supports in-app updates. Download newer distribution packages from the releases page.
- On Windows and Linux, WiCode stores settings, recent items and caches separately from Winc.
- On macOS, choose Check for Updates from the WiCode menu to upgrade from 0.0.1.

## 0.0.1 · 2026-12-19

- First standalone WiCode release for Apple Silicon and Intel Macs.
- Use project-specific AI providers, chat tabs, diff reviews and local tasks.
- Approve for me uses local checks and the current model to review commands. Risky or uncertain actions still require confirmation.
- Check for updates from the WiCode menu.
