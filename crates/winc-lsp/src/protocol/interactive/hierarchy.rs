//! The two-stage call and type hierarchy requests.
use super::*;

const MAX_ROOTS: usize = 8;
const MAX_ENTRIES: usize = 128;
const MAX_SITES: usize = 100;

/// The direct relationship to look up from a prepared symbol.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HierarchyDirection {
    /// Functions or methods that call the prepared item.
    IncomingCalls,
    /// Functions or methods called by the prepared item.
    OutgoingCalls,
    /// The prepared type's direct parents.
    Supertypes,
    /// The prepared type's direct descendants.
    Subtypes,
}

impl HierarchyDirection {
    pub(crate) fn prepare_method(self) -> &'static str {
        if self.calls() {
            "textDocument/prepareCallHierarchy"
        } else {
            "textDocument/prepareTypeHierarchy"
        }
    }

    pub(crate) fn resolve_method(self) -> &'static str {
        match self {
            Self::IncomingCalls => "callHierarchy/incomingCalls",
            Self::OutgoingCalls => "callHierarchy/outgoingCalls",
            Self::Supertypes => "typeHierarchy/supertypes",
            Self::Subtypes => "typeHierarchy/subtypes",
        }
    }

    /// Whether the request belongs to the server's call hierarchy capability.
    pub fn calls(self) -> bool {
        matches!(self, Self::IncomingCalls | Self::OutgoingCalls)
    }
}

/// A prepared symbol. The original JSON, including server data, stays opaque.
#[derive(Clone, Debug)]
pub struct HierarchyItem {
    /// Document containing the prepared symbol.
    pub uri: String,
    pub(crate) original: Arc<str>,
}

/// The items produced by the first request, alongside the requested relationship.
#[derive(Debug)]
pub struct HierarchyPreparation {
    /// Relationship requested after preparation.
    pub direction: HierarchyDirection,
    /// Candidate symbols at the requested position.
    pub items: Vec<HierarchyItem>,
    /// Whether preparation returned more candidates than could be followed.
    pub truncated: bool,
}

/// Direct callers, callees, supertypes or subtypes.
#[derive(Debug, Default)]
pub struct HierarchyResult {
    /// Entries in the server's order.
    pub entries: Vec<HierarchyEntry>,
    /// The reply could only be returned in part.
    pub truncated: bool,
}

/// A related symbol and the call sites, if supplied.
#[derive(Debug)]
pub struct HierarchyEntry {
    /// Display name of the related symbol.
    pub name: String,
    /// Location of the related declaration.
    pub location: Location,
    /// Positions of calls in the caller's source document.
    pub call_sites: Vec<Range>,
    /// The caller's document. For outgoing calls the client supplies this
    /// from the prepared symbol used to make the request.
    pub caller_uri: Option<String>,
}

pub(super) fn prepared(
    value: Value<'_>,
    direction: HierarchyDirection,
) -> Option<InteractiveResponse> {
    let mut items = Vec::new();
    let mut truncated = false;
    if !value.is_null() {
        for item in value.array()? {
            if items.len() == MAX_ROOTS {
                truncated = true;
                break;
            }
            if let Some(uri) = item.field("uri").and_then(Value::text) {
                items.push(HierarchyItem {
                    uri,
                    original: item.0.into(),
                });
            }
        }
    }
    Some(InteractiveResponse::HierarchyPrepared(
        HierarchyPreparation {
            direction,
            items,
            truncated,
        },
    ))
}

pub(super) fn resolved(value: Value<'_>, direction: HierarchyDirection) -> Option<HierarchyResult> {
    let mut result = HierarchyResult::default();
    if value.is_null() {
        return Some(result);
    }
    for entry in value.array()? {
        if result.entries.len() == MAX_ENTRIES {
            result.truncated = true;
            break;
        }
        if let Some(link) = link(entry, direction, &mut result.truncated) {
            result.entries.push(link);
        }
    }
    Some(result)
}

fn link(
    value: Value<'_>,
    direction: HierarchyDirection,
    truncated: &mut bool,
) -> Option<HierarchyEntry> {
    let item = match direction {
        HierarchyDirection::IncomingCalls => value.field("from")?,
        HierarchyDirection::OutgoingCalls => value.field("to")?,
        _ => value,
    };
    let uri = item.field("uri")?.text()?;
    let caller_uri = (direction == HierarchyDirection::IncomingCalls).then(|| uri.clone());
    let mut call_sites = Vec::new();
    if direction.calls()
        && let Some(ranges) = value.field("fromRanges").and_then(Value::array)
    {
        for span in ranges.filter_map(range) {
            if call_sites.len() == MAX_SITES {
                *truncated = true;
                break;
            }
            call_sites.push(span);
        }
    }
    Some(HierarchyEntry {
        name: item.field("name")?.text()?,
        location: Location {
            uri,
            range: range(item.field("range")?)?,
            selection: range(item.field("selectionRange")?)?,
            origin: None,
        },
        call_sites,
        caller_uri,
    })
}
