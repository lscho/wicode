# WiCode 桌面版发布与升级

[WiCode Release](../.github/workflows/wicode-macos.yml) 由稳定版本标签触发。[Windows 和 Linux 构建](../.github/workflows/wicode-native.yml) 与 macOS 并行执行。只有标签指向的提交已合入 `main`，且六个目标均通过校验，工作流才将同一份 GitHub Release 从草稿转为公开。推送 `main` 不会发版。`v0.0.1` 只提供 macOS 安装包。

| 平台 | 架构 | 构建产物 | 更新方式 |
| --- | --- | --- | --- |
| macOS | Apple Silicon、Intel | DMG | Sparkle 校验并安装 |
| Windows | ARM64、x64 | 当前用户 NSIS、全机 MSI、便携 ZIP | 安装版按原安装类型更新，便携版提示下载 |
| Linux | ARM64、x64 | AppImage、DEB、RPM、Arch 包 | AppImage 可在应用内更新，发行版包使用包管理器安装新版 |

## 构建记录

`lscho/wicode` 在 GitHub Actions 的仓库设置中停用了上游的 `release-tag.yml`、`release.yml`、`release-arch-repo.yml`、`issue-triage.yml`、`labels.yml`、`pull-requests.yml` 和 `pull-request-checks.yml`。这样推送 `main`、定时任务和标签发布不会再留下这些工作流的跳过记录。源码保留以便合并上游。若合并引入新的工作流文件，检查它的触发条件和仓库启用状态。

正式发布时，[Actions](https://github.com/lscho/wicode/actions) 中的一条 WiCode Release 记录包含六项平台构建和发布结果。可对照 [v0.0.2 构建记录](https://github.com/lscho/wicode/actions/runs/50483865391) 和 [发布附件](https://github.com/lscho/wicode/releases/tag/v0.0.2) 检查产物。手动演练与单独的签名预检各自生成一条记录。

## 发版

先在 `main` 更新根目录 `VERSION`（例如 `0.0.2`，没有 `v`）和 [中文](../release/common/notes-zh-cn.md)、[英文](../release/common/notes-en.md) 更新日志。新版本的日志放在最前面，以 `## 0.0.2 · YYYY-MM-DD` 为标题。提交并推送后，从干净的 `main` 执行以下命令。

```bash
git switch main
git pull --ff-only origin main
node --test release/common/wicode.test.mjs
version="$(node release/common/version.mjs)"
git tag -a "v$version" -m "WiCode v$version"
git push origin "refs/tags/v$version"
```

首个独立版本为 `v0.0.1`。工作流从标签提取版本并在编译前写入构建目录的 `VERSION`，因此即使只推新标签，命令行、关于页面、各平台安装包和更新源也使用标签版本。工作流不会自动改写主分支。合并上游时保留 WiCode 自己的版本，单独核对 [插件兼容版本](../crates/winc-version/src/lib.rs)。

在 Actions 页面选中 `main` 手动运行，勾选 `check_signing` 可用临时程序实测 Developer ID 签名和公证接口权限。保持未勾选并留空 `retry_tag` 可演练打包，使用临时签名及新生成的测试更新密钥，不上传产物。勾选 `native_only` 且留空 `retry_tag` 时，仅演练 Windows 和 Linux。选中正式标签运行或指定 `retry_tag` 会进入正式发布流程。已发布的版本不可覆盖，旧版本不可替换最新版本。上传中断后可在同一标签重跑，工作流复用尚未公开的草稿。

如果旧标签的打包脚本本身有问题，可只修复 `main` 上的发布流程，手动选 `main` 并填入 `retry_tag`（如 `v0.0.1`）。流程会确认标签仍指向主分支的祖先提交，且只有指定的工作流、签名脚本和流程文档发生变化。应用源码、版本文件、依赖锁、更新说明或公钥改变时拒绝发布。先前已公开的标签不会覆盖。

## 签名与公证

在 [Actions 配置](https://github.com/lscho/wicode/settings/secrets/actions) 中按下表配置。Apple 项使用桌面客户端相同的名称与格式。密钥不写入源码和日志。

| 存储 | 名称 | 内容 |
| --- | --- | --- |
| Secret | `APPLE_CERTIFICATE` | 包含私钥的 Developer ID Application P12 文件的 Base64 |
| Secret | `APPLE_CERTIFICATE_PASSWORD` | P12 密码 |
| Secret | `APPLE_API_KEY_P8` | App Store Connect 团队 API 密钥文件的 Base64 |
| Variable | `APPLE_SIGNING_IDENTITY` | 证书完整名称，包含团队 ID |
| Variable | `APPLE_API_KEY` | 上述 API 密钥的 Key ID |
| Variable | `APPLE_API_ISSUER` | Issuer ID |
| Secret | `WICODE_UPDATE_PRIVATE_KEY` | WiCode 各平台共用的 32 字节更新签名种子的 Base64 |
| Secret | `WINDOWS_CERTIFICATE` | 可选，Windows 代码签名 PFX 的 Base64 |
| Secret | `WINDOWS_CERTIFICATE_PASSWORD` | 可选，与 PFX 配套的密码 |

[公钥](../release/common/updates.pub) 随程序分发。首发使用的私钥另存在创建密钥的 macOS 登录钥匙串中，Sparkle 账户名为 `io.github.lscho.wicode`。妥善备份该密钥，续发必须保持签名连续。工作流在构建前核对公私钥是否匹配，并在签署更新源后用 Sparkle 工具复验。见 [Sparkle 发布指南](https://sparkle-project.org/documentation/publishing/)。

正式发布使用临时钥匙串，先签署嵌套组件和应用，再向 Apple 公证并附加票据。DMG 单独签名、公证和附加票据。挂载后核对架构、最低系统版本、应用标识、版本、更新源、签名团队及 Gatekeeper。任何一项失败都会停止发布。

## Windows 和 Linux

Windows 构建包含终端辅助进程和 WSL 文件监视程序。构建机会验证安装、文件关联、升级、卸载及便携目录。两个 Windows Secret 都为空时，工作流明确提示未启用 Authenticode。只配置其中之一、证书导入失败或签名不匹配会中止发布。Windows 使用独立 MSI UpgradeCode、注册表键及 `.wicode-project` 关联。

Linux 原生构建使用 glibc 2.28 基线。流程验证 AppImage 和 DEB 中的程序版本、桌面入口和图标，在容器内安装 RPM 和 Arch 包。Arch 附件用于本地安装，本流程不维护独立的软件仓库。

Windows 和 Linux 构建机只接收更新公钥。正式发布时，独立的发布任务对 Windows 两种安装包、AppImage 和对应更新源签名，逐项核对版本、操作系统、架构、安装类型、下载地址、长度和签名。程序从 `appcast-windows.xml`、`appcast-linux.xml` 读取 x64 更新，ARM64 文件名在 `.xml` 前加 `-arm64`。发布页的 `SHA256SUMS` 覆盖所有安装包、更新源和中英文更新说明。

## macOS 更新

更新器基于 Sparkle，使用 [GitHub 最新发布附件地址](https://docs.github.com/en/repositories/releasing-projects-on-github/linking-to-releases)。应用按自身架构读取 `appcast-macos-arm64.xml` 或 `appcast-macos-x86_64.xml`。更新源里的下载地址固定到对应的 `vX.Y.Z`，下载和安装使用同一份 DMG。发布前会核对两个更新源、两个安装包及上传后所有附件的 SHA-256。应用内更新日志来自同一版本的 `notes-en.md` 和 `notes-zh-cn.md`。

旧开发包沿用了上游版本号或未配置更新签名，首次切换请从 [WiCode Releases](https://github.com/lscho/wicode/releases/latest) 手动安装。后续版本可直接在应用内检查更新。
