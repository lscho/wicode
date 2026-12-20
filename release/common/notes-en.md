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
