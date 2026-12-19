//! File review and selective, conflict-checked undo of a completed turn.
use super::*;
use cap_std::fs::Dir;
use checkpoint::{DiskChange, Store};
use std::borrow::Cow;
use std::fmt::{self, Write as _};
use std::io;
use winc_editor::DocumentId;

fn error(e: io::Error) -> String {
    e.to_string()
}

impl Change {
    fn relative_path(&self) -> Result<PathBuf, String> {
        match &self.disk {
            Some(d) => Ok(d.path.clone()),
            None => files::relative(&self.path),
        }
    }

    pub(super) fn description(&self) -> String {
        if let Some(d) = &self.disk {
            let desc = d.description();
            return if d.observed {
                format!("{} · {desc}", t!("agent-checkpoint-observed"))
            } else {
                desc
            };
        }
        let hunks =
            winc_core::diff::line_hunks(self.before.as_deref().unwrap_or_default(), &self.after);
        t!("agent-hunks", count = hunks.len())
    }

    fn preview(&self, store: &Store) -> Result<Self, String> {
        let mut change = self.clone();
        if let Some(disk) = &self.disk {
            (change.before, change.after) = disk.preview(store).map_err(error)?;
        }
        Ok(change)
    }

    fn comment_sides(&self, store: &Store) -> io::Result<Option<[Cow<'_, str>; 2]>> {
        let Some(disk) = &self.disk else {
            return Ok(Some([
                Cow::Borrowed(self.before.as_deref().unwrap_or_default()),
                Cow::Borrowed(&self.after),
            ]));
        };
        let [before, after] = [&disk.before, &disk.after].map(|version| {
            version
                .as_ref()
                .map_or_else(|| Ok(Some(String::new())), |v| store.text(v))
        });
        Ok(before?
            .zip(after?)
            .map(|(a, b)| [Cow::Owned(a), Cow::Owned(b)]))
    }
}

#[derive(Debug)]
pub(super) struct TurnReview {
    document: DocumentId,
    session: String,
    root: PathBuf,
    anchors: BTreeMap<usize, DiffCommentAnchor>,
}

struct TurnPatch {
    text: String,
    row: usize,
    anchors: BTreeMap<usize, DiffCommentAnchor>,
}

impl TurnPatch {
    fn line(&mut self, text: fmt::Arguments<'_>) {
        let start = self.text.len();
        let _ = writeln!(self.text, "{text}");
        self.row += self.text.as_bytes()[start..]
            .iter()
            .filter(|&&b| b == b'\n')
            .count();
    }

    fn file(&mut self, path: &str, sides: [&str; 2]) {
        let lines = sides.map(winc_core::diff::lines);
        let mut remaining = [DIFF_LINES; 2];
        let mut omitted = 0;
        for hunk in winc_core::diff::line_hunks(sides[0], sides[1]) {
            let ranges = [hunk.old, hunk.new];
            let counts = [
                ranges[0].len().min(remaining[0]),
                ranges[1].len().min(remaining[1]),
            ];
            if counts != [0, 0] {
                let starts = ranges
                    .each_ref()
                    .map(|r| r.start + usize::from(!r.is_empty()));
                self.line(format_args!(
                    "@@ -{},{} +{},{} @@",
                    starts[0],
                    ranges[0].len(),
                    starts[1],
                    ranges[1].len()
                ));
            }
            for (side, range) in ranges.into_iter().enumerate() {
                let prefix = if side == 0 { '-' } else { '+' };
                omitted += range.len() - counts[side];
                remaining[side] -= counts[side];
                for at in range.take(counts[side]) {
                    if let Some(anchor) =
                        DiffCommentAnchor::turn_line(path, side == 0, at, &lines[side])
                    {
                        self.anchors.insert(self.row, anchor);
                    }
                    let line = truncate(lines[side][at].trim_end_matches(['\r', '\n']));
                    self.line(format_args!("{prefix}{line}"));
                }
            }
        }
        if omitted > 0 {
            self.line(format_args!("… {}", t!("agent-diff-more", count = omitted)));
        }
    }
}

struct TurnFile {
    index: usize,
    change: Change,
    interrupted: bool,
}

impl TurnFile {
    fn append(&mut self, next: &Change) {
        match (&mut self.change.disk, &next.disk) {
            (Some(first), Some(last)) => {
                self.interrupted |= first.after != last.before;
                first.after.clone_from(&last.after);
                first.observed |= last.observed;
            }
            (None, None) => {
                self.interrupted |= next.before.as_deref() != Some(&self.change.after);
                self.change.after.clone_from(&next.after);
            }
            _ => self.interrupted = true,
        }
    }
}

enum Prepared {
    Already,
    Text(Arc<Edit>, bool),
    File(DiskChange),
}

fn revert_hunk(before: &str, after: &str, n: &str) -> Result<String, String> {
    let at = n
        .parse::<usize>()
        .ok()
        .and_then(|n| n.checked_sub(1))
        .ok_or("Expected hunk number")?;
    let hunks = winc_core::diff::line_hunks(before, after);
    let selected = hunks.get(at).ok_or("Unknown hunk")?.old.clone();
    Ok(winc_core::diff::drop_changes(
        before,
        after,
        false,
        |_, range| {
            if range == selected {
                winc_core::diff::Pick::Apply
            } else {
                winc_core::diff::Pick::Skip
            }
        },
    ))
}

// Changes are appended in turn order. Old transcripts start with ungrouped
// records. Limit per-frame work to the individual visible prompt's changes.
pub(crate) fn changed_file_count(changes: &[Change], turn: usize) -> usize {
    let start = changes.partition_point(|c| c.turn < Some(turn));
    changes[start..]
        .iter()
        .take_while(|c| c.turn == Some(turn))
        .map(|c| {
            c.disk
                .as_ref()
                .map_or(Path::new(&c.path), |d| d.path.as_path())
        })
        .collect::<BTreeSet<_>>()
        .len()
}

impl AgentChat {
    fn turn_files(
        &self,
        requested: Option<usize>,
    ) -> Result<(usize, BTreeMap<PathBuf, TurnFile>), String> {
        let turn = requested
            .or_else(|| self.changes.last().and_then(|c| c.turn))
            .ok_or_else(|| t!("agent-no-turn-changes").to_owned())?;
        let mut paths: BTreeMap<PathBuf, TurnFile> = BTreeMap::new();
        for (i, c) in self
            .changes
            .iter()
            .enumerate()
            .filter(|(_, c)| c.turn == Some(turn))
        {
            let path = c.relative_path()?;
            if let Some(file) = paths.get_mut(&path) {
                file.append(c);
            } else {
                paths.insert(
                    path,
                    TurnFile {
                        index: i + 1,
                        change: c.clone(),
                        interrupted: false,
                    },
                );
            }
        }
        if paths.is_empty() {
            return Err(t!("agent-no-turn-changes").to_owned());
        }
        Ok((turn, paths))
    }
}

impl App {
    fn turn_review_anchor(&self, document: DocumentId, line: usize) -> Option<&DiffCommentAnchor> {
        let review = self.agent.turn_review.as_ref()?;
        (review.document == document
            && review.session == self.agent.chat.session_id()
            && self.agent_root() == Some(review.root.as_path()))
        .then(|| review.anchors.get(&line))
        .flatten()
    }

    pub(in crate::app) fn turn_review_comment_at(
        &self,
        document: DocumentId,
        y: f32,
    ) -> Option<DiffCommentAnchor> {
        let doc = self.editor.active().filter(|d| d.id == document)?;
        let area = self.layout.text;
        if y < area.y || y >= area.bottom() {
            return None;
        }
        let row =
            (doc.scroll_line + f64::from((y - area.y) / self.fonts.line_height)).floor() as usize;
        if row >= doc.row_count() {
            return None;
        }
        self.turn_review_anchor(document, doc.line_of_row(row))
            .cloned()
    }

    pub(crate) fn turn_review_has_comment(&self, document: DocumentId, line: usize) -> bool {
        self.turn_review_anchor(document, line)
            .is_some_and(|anchor| self.agent.chat.has_diff_comment(anchor))
    }

    pub(super) fn review_saved_change(&mut self, change: &Change) -> Result<(), String> {
        let store = self.agent.chat.checkpoint_store().map_err(error)?;
        self.show_agent_change(&change.preview(&store)?);
        Ok(())
    }

    pub(super) fn review_agent_turn(&mut self) -> Result<(), String> {
        self.review_agent_turn_at(None)
    }

    pub(super) fn review_agent_turn_at(&mut self, requested: Option<usize>) -> Result<(), String> {
        let (turn, paths) = self.agent.chat.turn_files(requested)?;
        let store = self.agent.chat.checkpoint_store().map_err(error)?;
        let mut text = String::new();
        for f in paths.values() {
            let _ = writeln!(
                text,
                "# {}  {}\n{}\n",
                f.index,
                f.change.path.escape_debug(),
                f.change.description()
            );
        }
        let help = if self.agent.chat.changes.last().and_then(|c| c.turn) == Some(turn) {
            t!("agent-checkpoint-select")
        } else {
            t!("agent-checkpoint-older")
        };
        let _ = writeln!(text, "{help}\n{}\n", t!("agent-turn-comment-help"));
        let mut patch = TurnPatch {
            row: text.lines().count(),
            text,
            anchors: BTreeMap::new(),
        };
        for f in paths.values() {
            let path = &f.change.path;
            let label = path.escape_debug();
            patch.line(format_args!("\n--- {label}\n+++ {label}"));
            if f.interrupted {
                patch.line(format_args!("{}", t!("agent-checkpoint-discontinuous")));
                continue;
            }
            if let Some([before, after]) = f.change.comment_sides(&store).map_err(error)? {
                patch.file(path, [&before, &after]);
            } else {
                let c = f.change.preview(&store)?;
                for line in diff_lines(c.before.as_deref().unwrap_or_default(), &c.after) {
                    let prefix = match line.kind {
                        DiffKind::Added => "+",
                        DiffKind::Removed => "-",
                        DiffKind::More => "",
                    };
                    patch.line(format_args!("{prefix}{}", truncate(&line.text)));
                }
            }
            if patch.text.len() > 8 * FILE_LIMIT {
                patch.line(format_args!("{}", t!("agent-checkpoint-more")));
                break;
            }
        }
        self.show_agent_detail(t!("agent-checkpoint-turn"), &patch.text, "turn.diff");
        self.agent.turn_review = self
            .editor
            .active()
            .zip(self.agent_root())
            .map(|(doc, root)| TurnReview {
                document: doc.id,
                session: self.agent.chat.session_id().to_owned(),
                root: root.to_path_buf(),
                anchors: patch.anchors,
            });
        Ok(())
    }

    fn check_disk_buffer(&self, root: &Path, d: &DiskChange) -> Result<(), String> {
        let path = root.join(&d.path);
        if self.editor.all_locked() || self.link.shared.opened_elsewhere(&path, self.link.key) {
            return Err(t!(
                "agent-worktree-buffer",
                path = path.display().to_string()
            ));
        }
        if let Some(doc) = self
            .editor
            .documents
            .iter()
            .find(|d| d.path.as_ref() == Some(&path))
        {
            if doc.is_dirty()
                || doc.in_provisional()
                || doc.readonly_reason().is_some()
                || self.disk.saves.running.contains(&doc.id)
            {
                return Err(t!(
                    "agent-worktree-buffer",
                    path = path.display().to_string()
                ));
            }
            if d.before.is_none() {
                return Err(t!(
                    "agent-undo-close-created",
                    path = path.display().to_string()
                ));
            }
        }
        Ok(())
    }

    fn prepare_undo(
        &self,
        files: &Files,
        dir: &Dir,
        store: &Store,
        c: &Change,
    ) -> Result<Prepared, String> {
        if let Some(d) = &c.disk {
            if d.check(dir, store).map_err(error)? {
                return Ok(Prepared::Already);
            }
            self.check_disk_buffer(&files.root, d)?;
            return Ok(Prepared::File(d.clone()));
        }
        let edit = files.reversion(&c.path, c.before.as_deref().unwrap_or_default())?;
        if edit.change.before == c.before {
            return Ok(Prepared::Already);
        }
        if edit.change.before.as_deref() != Some(&c.after) {
            return Err(t!("agent-undo-conflict").to_owned());
        }
        if self.reviewed_agent_buffer(&edit)?.is_some() && c.before.is_none() {
            return Err(t!("agent-undo-close-created", path = c.path.as_str()));
        }
        Ok(Prepared::Text(edit, c.before.is_none()))
    }

    fn restore_prepared(
        &mut self,
        files: &Files,
        dir: &Dir,
        store: &Store,
        item: Prepared,
    ) -> Result<(), String> {
        match item {
            Prepared::Already => Ok(()),
            Prepared::Text(edit, remove) => self.apply_agent_reversion(files, &edit, remove),
            Prepared::File(d) => {
                self.check_disk_buffer(&files.root, &d)?;
                let _writing = WorkspaceWrite::begin(&files.root.join(&d.path));
                d.restore(dir, store).map_err(error)?;
                let path = files.root.join(d.path);
                self.sync_documents(|p| p == path);
                Ok(())
            }
        }
    }

    fn undo_workspace(&mut self) -> Result<(Files, Dir, Store), String> {
        if self.agent.chat.running() {
            return Err(t!("agent-stop-before-undo").to_owned());
        }
        self.check_agent_worktree()?;
        let root = self
            .agent_root()
            .ok_or_else(|| t!("agent-workspace-needed").to_owned())?;
        if winc_backend::is_remote(root) {
            return Err(t!("agent-local-only").to_owned());
        }
        let dir = Dir::open_ambient_dir(root, cap_std::ambient_authority()).map_err(error)?;
        let files = Files::open(root, self.agent_buffers())?;
        Ok((
            files,
            dir,
            self.agent.chat.checkpoint_store().map_err(error)?,
        ))
    }

    pub(super) fn undo_agent_change(
        &mut self,
        index: &str,
        hunk: Option<&str>,
    ) -> Result<(), String> {
        let (files, dir, store) = self.undo_workspace()?;
        let at = index
            .parse::<usize>()
            .ok()
            .and_then(|n| n.checked_sub(1))
            .ok_or("Expected change number")?;
        let mut c = self
            .agent
            .chat
            .changes
            .get(at)
            .cloned()
            .ok_or("Unknown change")?;
        let item = self.prepare_undo(&files, &dir, &store, &c)?;
        let mut remaining = false;
        if let Some(n) = hunk
            && !matches!(item, Prepared::Already)
        {
            let (before, after) = if let Some(disk) = &c.disk {
                let read = |v: Option<&checkpoint::Version>| match v {
                    None => Ok(String::new()),
                    Some(v) => store
                        .text(v)
                        .map_err(error)?
                        .ok_or_else(|| t!("agent-checkpoint-whole-file").to_owned()),
                };
                (read(disk.before.as_ref())?, read(disk.after.as_ref())?)
            } else {
                (c.before.clone().unwrap_or_default(), c.after.clone())
            };
            let reverted = revert_hunk(&before, &after, n)?;
            if reverted != before {
                if let Some(disk) = &mut c.disk {
                    let raw = Files::open(&files.root, Buffers::new())?;
                    let edit = raw.reversion(
                        disk.path
                            .to_str()
                            .ok_or_else(|| t!("agent-checkpoint-whole-file").to_owned())?,
                        &reverted,
                    )?;
                    if edit.change.before.as_deref() != Some(after.as_str()) {
                        return Err(t!("agent-undo-conflict").to_owned());
                    }
                    let revision = raw
                        .commit_recorded(&edit, Some(&store))?
                        .ok_or("Missing checkpoint")?;
                    disk.after = revision.after;
                    let path = files.root.join(&disk.path);
                    self.sync_documents(|p| p == path);
                } else {
                    let edit = files.reversion(&c.path, &reverted)?;
                    if edit.change.before.as_deref() != Some(after.as_str()) {
                        return Err(t!("agent-undo-conflict").to_owned());
                    }
                    self.apply_agent_reversion(&files, &edit, false)?;
                    c.after = reverted;
                }
                remaining = true;
            }
        }
        if !remaining {
            self.restore_prepared(&files, &dir, &store, item)?;
        }
        let path = c.path.clone();
        self.agent.chat.invalidate_saved_changes();
        if remaining {
            self.agent.chat.changes[at] = c;
        } else {
            self.agent.chat.retain_branch_changes(|i, _| i != at);
        }
        self.agent_notice(t!("agent-reverted", path = path));
        Ok(())
    }

    pub(super) fn undo_agent_turn(&mut self, selection: &[&str]) -> Result<(), String> {
        let (files, dir, store) = self.undo_workspace()?;
        let (turn, mut paths) = self.agent.chat.turn_files(None)?;
        if selection.is_empty()
            && paths
                .values()
                .any(|f| f.change.disk.as_ref().is_some_and(|d| d.observed) || f.interrupted)
        {
            let list = paths
                .values()
                .map(|f| format!("{}  {}", f.index, f.change.path))
                .collect::<Vec<_>>()
                .join("\n");
            self.agent_notice(format!("{}\n\n{list}", t!("agent-checkpoint-select")));
            return Ok(());
        }
        if !selection.is_empty() && selection != ["all"] {
            let ids = selection
                .iter()
                .map(|s| {
                    s.parse::<usize>()
                        .map_err(|_| t!("agent-checkpoint-select").to_owned())
                })
                .collect::<Result<BTreeSet<_>, _>>()?;
            if !ids.iter().all(|i| paths.values().any(|f| f.index == *i)) {
                return Err(t!("agent-checkpoint-select").to_owned());
            }
            paths.retain(|_, f| ids.contains(&f.index));
        }
        let mut ready = Vec::new();
        for (path, f) in paths {
            if f.interrupted {
                return Err(format!(
                    "{} · {}",
                    path.display(),
                    t!("agent-checkpoint-discontinuous")
                ));
            }
            let item = self
                .prepare_undo(&files, &dir, &store, &f.change)
                .map_err(|e| format!("{} · {e}", path.display()))?;
            ready.push((path, item));
        }
        self.agent.chat.invalidate_saved_changes();
        let count = ready.len();
        for (index, (path, item)) in ready.into_iter().enumerate() {
            if let Err(e) = self.restore_prepared(&files, &dir, &store, item) {
                return Err(t!("agent-undo-incomplete", count = index, error = e));
            }
            self.agent.chat.retain_branch_changes(|_, c| {
                c.turn != Some(turn) || c.relative_path().as_ref() != Ok(&path)
            });
        }
        self.agent_notice(t!("agent-undo-turn-done", count = count));
        Ok(())
    }

    fn apply_agent_reversion(
        &mut self,
        files: &Files,
        edit: &Edit,
        remove: bool,
    ) -> Result<(), String> {
        if remove {
            if self.reviewed_agent_buffer(edit)?.is_some() {
                return Err(t!(
                    "agent-undo-close-created",
                    path = edit.change.path.as_str()
                ));
            }
            return files.remove_created(edit);
        }
        match self.apply_open_agent_edit(edit) {
            Decision::Allow => files.commit(edit),
            Decision::Buffer(..) => Ok(()),
            Decision::Error(error) => Err(error),
            Decision::Deny | Decision::Cancel | Decision::Text(_) => {
                Err(t!("agent-undo-conflict").to_owned())
            }
        }
    }
}
