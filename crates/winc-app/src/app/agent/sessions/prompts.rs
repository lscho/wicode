//! Small per-prompt cursors live in the atomic chat file alongside fold state.
//! Compacted model messages use the same immutable blocks as the active history.
use super::*;
use branching::{Boundary, Branches, OpenTurn, Prompt};

pub(super) fn write_folds(folds: &BTreeMap<usize, BTreeSet<usize>>) -> Json {
    Json::Object(
        folds
            .iter()
            .map(|(row, blocks)| {
                (
                    row.to_string(),
                    Json::Array(blocks.iter().map(|&b| Json::Number(b as f64)).collect()),
                )
            })
            .collect(),
    )
}

pub(super) fn read_folds(value: Option<&Json>, count: usize) -> BTreeMap<usize, BTreeSet<usize>> {
    let mut folds = BTreeMap::new();
    if let Some(values) = value.and_then(Json::as_object) {
        for (key, blocks) in values {
            if let Ok(row) = key.parse::<usize>()
                && row < count
                && let Some(blocks) = blocks.as_array()
            {
                folds.insert(
                    row,
                    blocks
                        .iter()
                        .filter_map(Json::as_number)
                        .filter(|n| *n >= 0.0 && n.fract() == 0.0)
                        .map(|n| n as usize)
                        .collect(),
                );
            }
        }
    }
    folds
}

fn index(obj: &Json, key: &str) -> io::Result<usize> {
    obj.get(key)
        .and_then(Json::as_number)
        .filter(|n| n.is_finite() && *n >= 0.0 && n.fract() == 0.0 && *n < usize::MAX as f64)
        .map(|n| n as usize)
        .ok_or_else(invalid)
}

fn boundary(b: Option<&Boundary>) -> Json {
    b.map_or(Json::Null, |b| {
        Json::object([
            ("thread", json_text(&b.thread)),
            ("turn", json_text(&b.turn)),
            ("after", Json::Number(b.after as f64)),
        ])
    })
}

fn read_boundary(v: Option<&Json>) -> io::Result<Option<Boundary>> {
    match v {
        None | Some(Json::Null) => Ok(None),
        Some(v) => Ok(Some(Boundary {
            thread: string(v, "thread").ok_or_else(invalid)?.into(),
            turn: string(v, "turn").ok_or_else(invalid)?.into(),
            after: index(v, "after")?,
        })),
    }
}

impl Branches {
    pub(super) fn metadata(&self) -> Json {
        let points = self
            .prompts
            .iter()
            .map(|(&ordinal, p)| {
                Json::object([
                    ("prompt", Json::Number(ordinal as f64)),
                    ("wire", Json::Number(p.wire as f64)),
                    ("changes", Json::Number(p.changes as f64)),
                    ("codex", boundary(p.codex.as_ref())),
                    (
                        "partial",
                        p.partial.as_ref().map_or(Json::Null, |open| {
                            Json::object([
                                ("from", Json::Number(open.from as f64)),
                                ("folds", write_folds(&open.folds)),
                                ("details", write_folds(&open.details)),
                                (
                                    "rows",
                                    Json::Array(
                                        open.rows.iter().map(|m| encode_message(m, true)).collect(),
                                    ),
                                ),
                            ])
                        }),
                    ),
                ])
            })
            .collect();
        Json::object([
            ("points", Json::Array(points)),
            ("codex", boundary(self.last_codex.as_ref())),
        ])
    }

    pub(super) fn read_metadata(value: Option<&Json>) -> io::Result<Self> {
        let Some(value) = value else {
            return Ok(Self::default());
        };
        let mut prompts = BTreeMap::new();
        for p in value
            .get("points")
            .and_then(Json::as_array)
            .ok_or_else(invalid)?
        {
            let partial = match p.get("partial") {
                None | Some(Json::Null) => None,
                Some(part) => {
                    let rows: Vec<_> = part
                        .get("rows")
                        .and_then(Json::as_array)
                        .ok_or_else(invalid)?
                        .iter()
                        .map(read_message)
                        .collect::<Option<_>>()
                        .ok_or_else(invalid)?;
                    Some(OpenTurn {
                        from: index(part, "from")?,
                        folds: read_folds(part.get("folds"), rows.len()),
                        details: read_folds(part.get("details"), rows.len()),
                        rows,
                    })
                }
            };
            prompts.insert(
                index(p, "prompt")?,
                Prompt {
                    wire: index(p, "wire")?,
                    changes: index(p, "changes")?,
                    codex: read_boundary(p.get("codex"))?,
                    partial,
                },
            );
        }
        Ok(Self {
            prompts,
            archived: Vec::new(),
            last_codex: read_boundary(value.get("codex"))?,
        })
    }
}
