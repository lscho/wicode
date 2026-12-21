//! 产品版本号。
//!
//! 版本号写在仓库根目录的 `VERSION` 文件里，编译时嵌入；发布脚本读的是同一个文件
//! （`release/common/version.mjs`）。各 crate 的包版本（`CARGO_PKG_VERSION`）不随发布变化：
//! 包版本参与编译产物的散列，一变所有 crate 都要从头重新编译，旧产物留在 `target` 里。

/// 产品版本号，例如 `0.1.592`。
pub const VERSION: &str = include_str!("../../../VERSION").trim_ascii();

/// Winc compatibility level of the integrated plugin host. Keep this in step
/// with upstream merges, independently of `WiCode`'s own release tags.
pub const PLUGIN_API_VERSION: &str = "0.3.1030";

/// Name shown by the app and operating system.
pub const PRODUCT_NAME: &str = "WiCode";

/// Command installed on the user's path.
pub const COMMAND_NAME: &str = "wicode";

/// Launch Services identifier for the macOS app bundle.
pub const MACOS_BUNDLE_ID: &str = "io.github.lscho.wicode";
