//! Count each stored output once per query. Keep only the active excerpt.
use super::*;
use crate::app::agent::history::{MatchPart, Occurrence};
use std::ops::{ControlFlow, Range};
use std::sync::mpsc::{self, Receiver};
use winc_search::Matcher;

#[derive(Hash)]
pub(crate) struct Snippet {
    pub(crate) text: String,
    pub(crate) hit: Range<usize>,
}

struct Task<T> {
    cancel: Cancel,
    done: Receiver<T>,
}

impl<T: Send + 'static> Task<T> {
    fn start(
        proxy: Option<&crate::winc::WindowProxy>,
        work: impl FnOnce(&Cancel) -> T + Send + 'static,
    ) -> Self {
        let cancel = Cancel::default();
        let worker = cancel.clone();
        let (send, done) = mpsc::channel();
        match proxy.cloned() {
            Some(proxy) => winc_editor::background::spawn(move || {
                let _ = send.send(work(&worker));
                let _ = proxy.send_event(UserEvent::AgentLogSearchReady);
            }),
            None => {
                let _ = send.send(work(&worker));
            }
        }
        Self { cancel, done }
    }
}

impl<T> Drop for Task<T> {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

type Counts = BTreeMap<Object, Option<usize>>;

#[derive(Default)]
pub(in crate::app::agent) struct Search {
    counts: Counts,
    queued: BTreeSet<Object>,
    pending: Option<Task<Counts>>,
    focus: Option<(Object, usize)>,
    loading: Option<Task<Option<Snippet>>>,
    snippet: Option<Arc<Snippet>>,
}

impl Search {
    pub(in crate::app::agent) fn lookup(&mut self, object: &Object) -> Option<Option<usize>> {
        if let Some(count) = self.counts.get(object) {
            return Some(*count);
        }
        self.queued.insert(object.clone());
        None
    }

    pub(in crate::app::agent) fn pending(&self) -> bool {
        self.pending.is_some() || !self.queued.is_empty() || self.loading.is_some()
    }

    pub(in crate::app::agent) fn count_pending(
        &mut self,
        store: Option<&checkpoint::Store>,
        pattern: &Arc<Matcher>,
        proxy: Option<&crate::winc::WindowProxy>,
    ) -> bool {
        let mut changed = self.receive_counts();
        if self.pending.is_none() && !self.queued.is_empty() {
            let queued = std::mem::take(&mut self.queued);
            let store = store.cloned();
            let pattern = pattern.clone();
            self.pending = Some(Task::start(proxy, move |cancel| {
                let mut counts = Counts::new();
                for object in queued {
                    if cancel.is_cancelled() {
                        break;
                    }
                    let result = store
                        .as_ref()
                        .and_then(|store| object.read(store, cancel).ok());
                    let count = result.map(|text| {
                        let mut n = 0;
                        let _ = pattern.find_all(&text, |_, _| {
                            n += 1;
                            if n % 1024 == 0 && cancel.is_cancelled() {
                                ControlFlow::Break(())
                            } else {
                                ControlFlow::Continue(())
                            }
                        });
                        n
                    });
                    counts.insert(object, count);
                }
                counts
            }));
            changed |= self.receive_counts();
        }
        changed
    }

    fn receive_counts(&mut self) -> bool {
        let Some(done) = self
            .pending
            .as_ref()
            .and_then(|task| task.done.try_recv().ok())
        else {
            return false;
        };
        self.pending = None;
        for (object, count) in done {
            self.queued.remove(&object);
            self.counts.insert(object, count);
        }
        true
    }

    pub(in crate::app::agent) fn focus(
        &mut self,
        (hit, messages): (Option<Occurrence>, &[Message]),
        store: Option<&checkpoint::Store>,
        pattern: &Arc<Matcher>,
        proxy: Option<&crate::winc::WindowProxy>,
    ) -> bool {
        let focus = hit.filter(|h| h.part == MatchPart::Log).and_then(|hit| {
            Some((
                messages.get(hit.row)?.command_log()?.object.clone()?,
                hit.nth,
            ))
        });
        if self.focus != focus {
            self.focus = focus.clone();
            self.loading = None;
            self.snippet = None;
            if let (Some((object, nth)), Some(store)) = (focus, store.cloned()) {
                let pattern = pattern.clone();
                self.loading = Some(Task::start(proxy, move |cancel| {
                    let text = object.read(&store, cancel).ok()?;
                    snippet(&text, &pattern, nth, cancel)
                }));
            }
        }
        if let Some(result) = self
            .loading
            .as_ref()
            .and_then(|task| task.done.try_recv().ok())
        {
            self.loading = None;
            self.snippet = result.map(Arc::new);
            return true;
        }
        false
    }

    pub(in crate::app::agent) fn snippet(
        &self,
        hit: Occurrence,
        message: &Message,
    ) -> Option<Arc<Snippet>> {
        let (object, nth) = self.focus.as_ref()?;
        (hit.part == MatchPart::Log
            && hit.nth == *nth
            && message.command_log()?.object.as_ref()? == object)
            .then(|| self.snippet.clone())
            .flatten()
    }
}

fn snippet(text: &str, pattern: &Matcher, nth: usize, cancel: &Cancel) -> Option<Snippet> {
    let mut found = None;
    let mut prior = 0;
    let mut index = 0;
    let _ = pattern.find_all(text, |start, end| {
        if index % 1024 == 0 && cancel.is_cancelled() {
            return ControlFlow::Break(());
        }
        if index == nth {
            found = Some(start..end);
            return ControlFlow::Break(());
        }
        index += 1;
        prior = end;
        ControlFlow::Continue(())
    });
    let hit = found?;
    let left = suffix_start(text, hit.start.saturating_sub(512)).max(prior);
    let context = &text[left..hit.start];
    let left = context
        .rmatch_indices('\n')
        .nth(3)
        .map(|(n, _)| n)
        .or_else(|| context.find('\n'))
        .map_or(left, |n| left + n + 1);
    let right = prefix_end(text, hit.end + 1024);
    let context = &text[hit.end..right];
    let right = context
        .match_indices('\n')
        .nth(5)
        .map(|(n, _)| n)
        .or_else(|| context.rfind('\n'))
        .map_or(right, |n| hit.end + n);
    Some(Snippet {
        text: text[left..right].to_owned(),
        hit: hit.start - left..hit.end - left,
    })
}
