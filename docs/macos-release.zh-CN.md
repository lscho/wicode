# WiCode 的 macOS 发布与升级

[WiCode macOS](../.github/workflows/wicode-macos.yml) 在推送稳定标签时构建 Apple Silicon 和 Intel 安装包。只有标签指向的提交已合入 `main`，且两个架构均通过校验，工作流才会公开发布。直接推送 `main` 不发版。

## 发版

先在 `main` 更新根目录 `VERSION`（例如 `0.0.2`，没有 `v`）和 [中文](../release/macos/notes-zh-cn.md)、[英文](../release/macos/notes-en.md) 更新日志。新版本的日志放在最前面，以 `## 0.0.2 · YYYY-MM-DD` 为标题。提交并推送后，从干净的 `main` 执行以下命令。

```bash
git switch main
git pull --ff-only origin main
node --test release/macos/wicode.test.mjs
version="$(node release/common/version.mjs)"
git tag -a "v$version" -m "WiCode v$version"
git push origin "refs/tags/v$version"
```

首个独立版本为 `v0.0.1`。工作流从标签提取版本并在编译前写入构建目录的 `VERSION`，因此即使只推新标签，命令行、关于页面、应用包、DMG 和更新源也使用标签版本。工作流不会自动改写主分支。合并上游时保留 WiCode 自己的版本，单独核对 [插件兼容版本](../crates/winc-version/src/lib.rs)。

在 Actions 页面选中 `main` 手动运行，勾选 `check_signing` 可用临时程序实测 Developer ID 签名和公证接口权限。保持未勾选并留空 `retry_tag` 可演练打包，使用临时签名及新生成的测试更新密钥，不上传产物。选中正式标签运行会进入正式发布流程。已发布的版本不可覆盖，旧版本不可替换最新版本。上传中断后可在同一标签重跑，工作流复用尚未公开的草稿。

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
| Secret | `WICODE_UPDATE_PRIVATE_KEY` | WiCode 专属 Sparkle 32 字节种子的 Base64 |

[公钥](../release/macos/updates.pub) 随程序分发。首发使用的私钥另存在创建密钥的 macOS 登录钥匙串中，Sparkle 账户名为 `io.github.lscho.wicode`。妥善备份该密钥，续发必须保持签名连续。工作流在构建前核对公私钥是否匹配，并在签署更新源后用 Sparkle 工具复验。见 [Sparkle 发布指南](https://sparkle-project.org/documentation/publishing/)。

正式发布使用临时钥匙串，先签署嵌套组件和应用，再向 Apple 公证并附加票据。DMG 单独签名、公证和附加票据。挂载后核对架构、最低系统版本、应用标识、版本、更新源、签名团队及 Gatekeeper。任何一项失败都会停止发布。

## 获取更新

更新器基于 Sparkle，使用 [GitHub 最新发布附件地址](https://docs.github.com/en/repositories/releasing-projects-on-github/linking-to-releases)。应用按自身架构读取 `appcast-macos-arm64.xml` 或 `appcast-macos-x86_64.xml`。更新源里的下载地址固定到对应的 `vX.Y.Z`，下载和安装使用同一份 DMG。发布前会核对两个更新源、两个安装包及上传后所有附件的 SHA-256。应用内更新日志来自同一版本的 `notes-en.md` 和 `notes-zh-cn.md`。

旧开发包沿用了上游版本号或未配置更新签名，首次切换请从 [WiCode Releases](https://github.com/lscho/wicode/releases/latest) 手动安装。后续版本可直接在应用内检查更新。
