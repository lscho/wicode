//! 首次启动时将旧版数据复制到 `WiCode` 的用户目录。

#![allow(clippy::disallowed_methods, reason = "只访问本机的应用数据目录")]

use std::ffi::CString;
use std::fs;
use std::io::{self, ErrorKind};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

const ENTRIES: &[&str] = &[
    "config.json",
    "config.json.bak",
    "state.json",
    "themes",
    "backups",
    "terminals",
    "agent-chats",
];

pub(crate) fn import_winc_profile() -> Result<(), String> {
    let Some(config) = winc_config::config_path() else {
        return Ok(());
    };
    let Some(current) = config.parent() else {
        return Ok(());
    };
    import_profile(current)
        .map(|_| ())
        .map_err(|error| winc_i18n::t!("app-profile-import-failed", error = error.to_string()))
}

fn import_profile(current: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(current) {
        Ok(_) => return Ok(false),
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let legacy = current.with_file_name("winc");
    match fs::metadata(&legacy) {
        Ok(metadata) if metadata.is_dir() => {}
        Ok(_) => return Ok(false),
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    }

    let root = current.parent().ok_or(ErrorKind::InvalidInput)?;
    let staged = tempfile::Builder::new()
        .prefix(".wicode-import-")
        .tempdir_in(root)?;
    fs::set_permissions(staged.path(), fs::Permissions::from_mode(0o700))?;
    for name in ENTRIES {
        copy_entry(&legacy.join(name), &staged.path().join(name))?;
    }
    if publish(staged.path(), current)? {
        let _ = staged.keep();
        winc_config::files::sync_dir(root);
        return Ok(true);
    }
    Ok(false)
}

fn copy_entry(source: &Path, target: &Path) -> io::Result<()> {
    let kind = match fs::symlink_metadata(source) {
        Ok(metadata) => metadata.file_type(),
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    if kind.is_dir() {
        let entries = match fs::read_dir(source) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        fs::create_dir(target)?;
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name();
            let ext = Path::new(&name).extension().and_then(|e| e.to_str());
            if name == ".lock"
                || name.as_encoded_bytes().starts_with(b".tmp")
                || matches!(ext, Some("lock" | "lease" | "tmp" | "sock"))
            {
                continue;
            }
            copy_entry(&entry.path(), &target.join(name))?;
        }
    } else if kind.is_file() || (kind.is_symlink() && source.is_file()) {
        // Materialize linked files so subsequent writes use the new profile's own copy.
        match fs::copy(source, target) {
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn publish(from: &Path, to: &Path) -> io::Result<bool> {
    let from = CString::new(from.as_os_str().as_bytes())?;
    let to = CString::new(to.as_os_str().as_bytes())?;
    // SAFETY: Both pointers are NUL-terminated and live for the duration of this call.
    if unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) } == 0 {
        return Ok(true);
    }
    let error = io::Error::last_os_error();
    if error.kind() == ErrorKind::AlreadyExists {
        return Ok(false);
    }
    Err(error)
}

#[cfg(test)]
mod tests;
