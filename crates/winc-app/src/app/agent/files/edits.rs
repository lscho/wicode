//! Validate each replacement against the original, then apply the entire file once.
use super::*;
use sha2::{Digest, Sha256};

impl Files {
    pub(in crate::app::agent) fn observe(&self, path: &Path, value: &str) {
        self.observed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(path.to_owned(), Sha256::digest(value.as_bytes()).into());
    }

    pub(super) fn check_observation(
        &self,
        path: &Path,
        current: Option<&str>,
    ) -> Result<(), String> {
        if let Some(previous) = self
            .observed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(path)
            .copied()
            && !current
                .is_some_and(|text| <[u8; 32]>::from(Sha256::digest(text.as_bytes())) == previous)
        {
            return Err("The file changed since read_file. Read the current file and reconcile the changes before editing.".to_owned());
        }
        Ok(())
    }
}

pub(super) fn replace(original: &str, args: &ToolArgs) -> Result<String, String> {
    let edits = if let Some(list) = args.0.get("edits") {
        if args.0.get("old_text").is_some() || args.0.get("new_text").is_some() {
            return Err("Use edits or one replacement, not both.".into());
        }
        list.as_array()
            .filter(|items| (1..=64).contains(&items.len()))
            .ok_or("Expected 1 to 64 edits")?
    } else {
        std::slice::from_ref(&args.0)
    };
    let mut ranges = Vec::with_capacity(edits.len());
    let crlf = original.contains("\r\n") && !original.replace("\r\n", "").contains('\n');
    let newline = |s: &str| {
        if crlf {
            s.replace("\r\n", "\n").replace('\n', "\r\n")
        } else {
            s.to_owned()
        }
    };
    for (i, edit) in edits.iter().enumerate() {
        let old = newline(
            edit.get("old_text")
                .and_then(Json::as_str)
                .ok_or("Missing old_text")?,
        );
        let new = newline(
            edit.get("new_text")
                .and_then(Json::as_str)
                .ok_or("Missing new_text")?,
        );
        if old.is_empty() {
            return Err("old_text must not be empty".into());
        }
        let Some(start) = original.find(&old) else {
            return Err(format!(
                "Edit {}: old_text not found. Read the current file and use its exact text.",
                i + 1
            ));
        };
        if original.rfind(&old) != Some(start) {
            return Err(format!(
                "Edit {}: old_text has multiple matches. Include more surrounding lines.",
                i + 1
            ));
        }
        ranges.push((start, start + old.len(), new));
    }
    ranges.sort_unstable_by_key(|r| r.0);
    let mut result = String::new();
    let mut at = 0;
    for (start, end, new) in ranges {
        if start < at {
            return Err("Overlapping edits. Use distinct ranges in the original file.".into());
        }
        if result
            .len()
            .saturating_add(start - at)
            .saturating_add(new.len())
            > MAX_TEXT
        {
            return Err("Proposed change exceeds the text limit".into());
        }
        result.push_str(&original[at..start]);
        result.push_str(&new);
        at = end;
    }
    result.push_str(&original[at..]);
    Ok(result)
}

/// Cheap checks on the exact new contents, including unsaved documents.
pub(in crate::app::agent) fn diagnostics(change: &Change) -> String {
    let before = change.before.as_deref().unwrap_or_default();
    let mut notes = String::new();
    if change.path.ends_with(".json") && Json::parse(&change.after).is_none() {
        notes.push_str("\nCheck: the new file could not be parsed as JSON.");
    }
    for (index, line) in change
        .after
        .lines()
        .enumerate()
        .filter(|(_, line)| line.starts_with("<<<<<<< ") || line.starts_with(">>>>>>> "))
        .take(4)
    {
        if !before.contains(line) {
            notes.push_str(&format!(
                "\nCheck line {}: possible unresolved merge conflict marker.",
                index + 1
            ));
        }
    }
    notes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multi_edits_preserve_endings_reject_overlap_and_detect_stale_files() {
        let args = |s: &str| ToolArgs(Json::parse(s).unwrap());
        let edits = args(
            r#"{"edits":[{"old_text":"b\n","new_text":"c\n"},{"old_text":"a","new_text":"b"}]}"#,
        );
        assert_eq!(replace("a\r\nb\r\n", &edits).unwrap(), "b\r\nc\r\n");
        let overlapping =
            args(r#"{"edits":[{"old_text":"bc","new_text":""},{"old_text":"ab","new_text":"A"}]}"#);
        assert!(replace("abc", &overlapping).is_err());
        assert!(replace("aaa", &args(r#"{"old_text":"aa","new_text":"a"}"#)).is_err());
        let root = tempfile::tempdir().unwrap();
        let f = Files::open(root.path(), Buffers::new()).unwrap();
        f.observe(Path::new("a"), "old");
        std::fs::write(root.path().join("a"), "new").unwrap();
        let call = ai::ToolCall {
            id: "1".into(),
            name: "write_file".into(),
            arguments: r#"{"path":"a","content":"next"}"#.into(),
        };
        assert!(f.prepare(&call).is_err());
        f.observe(Path::new("a"), "new");
        assert!(f.prepare(&call).is_ok());
    }
}
