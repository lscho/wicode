//! Resolve prepared hierarchy items on the server that issued them.
use super::{features::Feature, *};
use std::sync::mpsc::Sender;
use winc_lsp::{
    HierarchyDirection, HierarchyPreparation, HierarchyResult, InteractiveRequest,
    InteractiveResponse, PositionEncoding, Request, Response,
};

struct Batch {
    reply: Sender<(PositionEncoding, Response)>,
    encoding: PositionEncoding,
    waiting: usize,
    slots: Vec<Option<HierarchyResult>>,
    truncated: bool,
}

#[derive(Clone)]
pub(super) struct Follow {
    batch: Rc<RefCell<Batch>>,
    index: usize,
    caller: Option<String>,
}

impl Follow {
    pub(super) fn receive(self, result: Result<Response, RequestError>) {
        let mut batch = self.batch.borrow_mut();
        if let Ok(Response::Interactive(InteractiveResponse::Hierarchy(mut hierarchy))) = result {
            if let Some(caller) = self.caller {
                for entry in &mut hierarchy.entries {
                    entry.caller_uri = Some(caller.clone());
                }
            }
            batch.slots[self.index] = Some(hierarchy);
        } else {
            batch.truncated = true;
        }
        batch.waiting -= 1;
        if batch.waiting == 0 && batch.slots.iter().any(Option::is_some) {
            let mut result = HierarchyResult {
                truncated: batch.truncated,
                ..Default::default()
            };
            for hierarchy in std::mem::take(&mut batch.slots).into_iter().flatten() {
                result.truncated |= hierarchy.truncated;
                result.entries.extend(hierarchy.entries);
            }
            let _ = batch.reply.send((
                batch.encoding,
                Response::Interactive(InteractiveResponse::Hierarchy(result)),
            ));
        }
    }
}

impl App {
    pub(super) fn resolve_agent_hierarchy(
        &mut self,
        doc: DocumentId,
        revision: u64,
        key: ServerKey,
        encoding: PositionEncoding,
        prepared: HierarchyPreparation,
        reply: Sender<(PositionEncoding, Response)>,
    ) {
        let waiting = prepared.items.len();
        if waiting == 0 {
            let empty = InteractiveResponse::Hierarchy(HierarchyResult {
                truncated: prepared.truncated,
                ..Default::default()
            });
            let _ = reply.send((encoding, Response::Interactive(empty)));
            return;
        }
        let batch = Rc::new(RefCell::new(Batch {
            reply,
            encoding,
            waiting,
            slots: (0..waiting).map(|_| None).collect(),
            truncated: prepared.truncated,
        }));
        let direction = prepared.direction;
        for (index, item) in prepared.items.into_iter().enumerate() {
            let follow = Follow {
                batch: batch.clone(),
                index,
                caller: (direction == HierarchyDirection::OutgoingCalls).then(|| item.uri.clone()),
            };
            if !self.request_lsp_to(
                doc,
                key.clone(),
                Feature::AgentHierarchy(follow.clone()),
                move |doc, caps| {
                    (doc.revision == revision && caps.interactive.supports_hierarchy(direction))
                        .then(|| {
                            Request::Interactive(InteractiveRequest::ResolveHierarchy(
                                direction,
                                item.clone(),
                            ))
                        })
                },
            ) {
                follow.receive(Err(RequestError::Unsupported));
            }
        }
    }
}
