//! 凭据存取规则的测试，使用进程内的表。

use std::sync::atomic::{AtomicU64, Ordering};

use super::*;

/// 返回用户名为 `username` 的凭据；密码在运行时生成，每次调用都不同。
fn credential(username: &str) -> Credential {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let serial = NEXT.fetch_add(1, Ordering::Relaxed);
    Credential {
        username: username.to_owned(),
        password: format!("{}-{serial}", std::process::id()),
    }
}

/// 保存后按地址或按用户名都能取回；指定的用户名与保存的不同时没有结果。
#[test]
fn a_saved_credential_is_found_by_origin_and_by_username() {
    let origin = "https://find.credentials.test";
    let alice = credential("alice");
    assert!(find(origin, None).is_none());
    assert!(save(origin, &alice));
    assert!(find(origin, None).as_ref() == Some(&alice));
    assert!(find(origin, Some("alice")).as_ref() == Some(&alice));
    assert!(find(origin, Some("bob")).is_none());
}

#[test]
fn ai_keys_are_resolved_only_in_the_wicode_service() {
    let url = "https://legacy-ai.credentials.test/v1";
    let id = "branding-legacy-key-fixture";
    let key = "test-key-for-legacy-service";
    let old = format!("{url}\n{key}");
    assert!(imp::set("Winc AI", id, &old));
    let config = winc_config::Config {
        ai_base_url: Some(url.into()),
        ..Default::default()
    };
    let mut endpoint = winc_editor::ai::service_endpoint_for(config.ai_default_service());
    endpoint.api_key = Some("stale".into());
    assert!(unlock_ai_key(&mut endpoint, Some(id)).is_err());
    assert!(endpoint.api_key.is_none());
    assert!(imp::set(AI, id, &format!("{url}\nnew-key")));
    unlock_ai_key(&mut endpoint, Some(id)).unwrap();
    assert_eq!(endpoint.api_key.as_deref(), Some("new-key"));
    imp::delete(AI, id);
    assert!(unlock_ai_key(&mut endpoint, Some(id)).is_err());
    assert_eq!(imp::get("Winc AI", id), Some(old));
    imp::delete("Winc AI", id);
}

#[test]
fn saving_and_forgetting_credentials_leaves_winc_entries_intact() {
    let origin = "https://isolated.credentials.test";
    let previous = "legacy-user\nlegacy-test-key";
    assert!(imp::set("Winc Git", origin, previous));
    let current = credential("wicode-user");
    assert!(save(origin, &current));
    assert!(find(origin, None).as_ref() == Some(&current));
    forget(origin, Some(&current.username));
    assert!(find(origin, None).is_none());
    assert_eq!(imp::get("Winc Git", origin).as_deref(), Some(previous));
    imp::delete("Winc Git", origin);

    let account = "isolated-mcp-test";
    assert!(imp::set("Winc MCP", account, "legacy-token"));
    assert!(save_mcp(account, "new-token"));
    assert_eq!(find_mcp(account).as_deref(), Some("new-token"));
    assert!(forget_mcp(account));
    assert_eq!(
        imp::get("Winc MCP", account).as_deref(),
        Some("legacy-token")
    );
    imp::delete("Winc MCP", account);
}

/// 插件机密设置按插件分开：列出和删除只涉及该插件的条目，标识互为前缀的插件不受影响。
#[test]
fn plugin_secrets_are_scoped_to_their_plugin() {
    let (plugin, neighbour) = ("scope.credentials", "scope.credentialsx");
    assert!(save_plugin_secret(plugin, "token", "t-1"));
    assert!(save_plugin_secret(plugin, "other", "o-1"));
    assert!(save_plugin_secret(neighbour, "token", "n-1"));
    assert_eq!(plugin_secret_keys(plugin), ["other", "token"]);
    assert_eq!(find_plugin_secret(plugin, "token").as_deref(), Some("t-1"));
    assert_eq!(forget_plugin_secrets(plugin), 2);
    assert!(plugin_secret_keys(plugin).is_empty());
    assert_eq!(
        find_plugin_secret(neighbour, "token").as_deref(),
        Some("n-1")
    );
    forget_plugin_secret(neighbour, "token");
    assert!(find_plugin_secret(neighbour, "token").is_none());
}
