//! 技能：工作区里的 `.wicode/skills/<名称>/SKILL.md`。
//!
//! 文件头部用 `---` 围起的几行写元数据，其余部分在技能被选中时接进系统提示：
//!
//! ```text
//! ---
//! name: commit
//! description: 写提交说明
//! tools: read_file, run_command
//! ---
//! 先看 `git diff`，再按仓库习惯写一条提交说明。
//! ```
//!
//! `name` 省略时用目录名，`tools` 省略时不限制工具。用户目录下的 `~/.wicode/skills` 也会读取，
//! 同名的以工作区里的为准。

// 技能只在本机工作区读取（远端工作区不启用 Agent），因此直接用标准库读写文件。
#![allow(
    clippy::disallowed_methods,
    reason = "技能只在本机工作区读取；远端工作区不启用 Agent"
)]

use std::path::{Path, PathBuf};

/// 一个技能。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Skill {
    /// 名称，同时也是 `/名称` 的写法。
    pub(crate) name: String,
    /// 一句话说明，列在选择菜单里。
    pub(crate) description: String,
    /// 选中时接进系统提示的正文。
    pub(crate) body: String,
    /// 允许使用的工具名；`None` 表示不限制。
    pub(crate) tools: Option<Vec<String>>,
}

/// 技能正文最多带进提示的字数：再长的写不进上下文，也没有必要。
const BODY_LIMIT: usize = 8 << 10;

/// 读取工作区 `root` 和用户目录下的技能，按名称排序。
pub(crate) fn discover(root: Option<&Path>) -> Vec<Skill> {
    let mut skills: Vec<Skill> = Vec::new();
    if root.is_some_and(winc_backend::is_remote) {
        return skills;
    }
    for dir in skill_dirs(root) {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut paths = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .collect::<Vec<_>>();
        paths.sort();
        for path in paths {
            let file = if path.is_dir() {
                path.join("SKILL.md")
            } else {
                path
            };
            if file.file_name().and_then(|name| name.to_str()) != Some("SKILL.md") {
                continue;
            }
            if let Some(root) = root
                && dir.starts_with(root)
                && !file
                    .canonicalize()
                    .ok()
                    .zip(root.canonicalize().ok())
                    .is_some_and(|(path, base)| path.starts_with(base))
            {
                continue;
            }
            let Some(skill) = read_skill(&file) else {
                continue;
            };
            // 同名的技能：工作区里的先读到，用户目录里的让位。
            if !skills.iter().any(|known| known.name == skill.name) {
                skills.push(skill);
            }
        }
    }
    skills.sort_by(|a, b| a.name.cmp(&b.name));
    skills
}

/// 依次返回工作区和用户目录的技能目录。
fn skill_dirs(root: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(root) = root {
        dirs.extend([
            root.join(winc_config::PROJECT_SETTINGS_DIR).join("skills"),
            root.join(".agents/skills"),
        ]);
    }
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    if let Some(home) = home {
        let home = PathBuf::from(home);
        dirs.extend([home.join(".wicode/skills"), home.join(".agents/skills")]);
    }
    dirs
}

/// 读取并解析一个 `SKILL.md`；文件不存在或没有内容时返回 `None`。
fn read_skill(file: &Path) -> Option<Skill> {
    use std::io::Read;
    let f = std::fs::File::open(file).ok()?;
    if !f.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    f.take(64 << 10).read_to_end(&mut bytes).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let fallback = file
        .parent()
        .and_then(Path::file_name)
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (meta, body) = split_front_matter(&text);
    let mut name = fallback;
    let mut description = String::new();
    let mut tools = None;
    for line in meta.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim().trim_matches('"').trim();
        match key.trim() {
            "name" if !value.is_empty() => name = value.to_owned(),
            "description" => description = value.to_owned(),
            "tools" => {
                let list = value
                    .split(',')
                    .map(str::trim)
                    .filter(|tool| !tool.is_empty())
                    .map(str::to_owned)
                    .collect::<Vec<_>>();
                if !list.is_empty() {
                    tools = Some(list);
                }
            }
            _ => {}
        }
    }
    let body = body.trim().to_owned();
    if name.is_empty() || (body.is_empty() && description.is_empty()) {
        return None;
    }
    if description.is_empty() {
        description = body.lines().next().unwrap_or("").trim().to_owned();
    }
    let body = match body.char_indices().nth(BODY_LIMIT) {
        Some((end, _)) => format!("{}…", &body[..end]),
        None => body,
    };
    Some(Skill {
        name,
        description,
        body,
        tools,
    })
}

/// 分开头部元数据和正文：头部由首尾两行 `---` 围起；没有头部时元数据为空。
fn split_front_matter(text: &str) -> (&str, &str) {
    let text = text.trim_start_matches('\u{feff}');
    let Some(rest) = text.strip_prefix("---") else {
        return ("", text);
    };
    let rest = rest.trim_start_matches(['\r', '\n']);
    let Some(end) = rest.find("\n---") else {
        return ("", text);
    };
    let meta = &rest[..end];
    let body = &rest[end + "\n---".len()..];
    (meta, body.trim_start_matches(['\r', '\n']))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_front_matter_and_body() {
        let text = "---\nname: commit\ndescription: 写提交说明\ntools: read_file, run_command\n---\n看 git diff 再写。\n";
        let (meta, body) = split_front_matter(text);
        assert!(meta.contains("name: commit"));
        assert_eq!(body, "看 git diff 再写。\n");
    }

    #[test]
    fn a_file_without_front_matter_keeps_the_body() {
        let (meta, body) = split_front_matter("就是正文\n第二行");
        assert!(meta.is_empty());
        assert_eq!(body, "就是正文\n第二行");
    }

    #[test]
    fn reads_a_skill_file_with_front_matter() {
        let dir = std::env::temp_dir().join(format!("winc-skill-front-{}", std::process::id()));
        let folder = dir.join("commit");
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("SKILL.md");
        std::fs::write(
            &file,
            "---\nname: commit\ndescription: 写提交说明\ntools: read_file, run_command\n---\n看 git diff 再写。\n",
        )
        .unwrap();
        let skill = read_skill(&file).unwrap();
        assert_eq!(skill.name, "commit");
        assert_eq!(skill.description, "写提交说明");
        assert_eq!(
            skill.tools,
            Some(vec!["read_file".to_owned(), "run_command".to_owned()])
        );
        assert_eq!(skill.body, "看 git diff 再写。");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_skill_without_front_matter_uses_its_folder_name() {
        let dir = std::env::temp_dir().join(format!("winc-skill-plain-{}", std::process::id()));
        let folder = dir.join("review");
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("SKILL.md");
        std::fs::write(&file, "读改动\n再写意见\n").unwrap();
        let skill = read_skill(&file).unwrap();
        assert_eq!(skill.name, "review");
        assert_eq!(skill.description, "读改动");
        assert_eq!(skill.body, "读改动\n再写意见");
        assert_eq!(skill.tools, None);
        // 没有名字或没有内容的都不算技能。
        std::fs::write(&file, "  \n").unwrap();
        assert!(read_skill(&file).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
