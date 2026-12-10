//! Read bounded supporting evidence from the version cited by a changed excerpt.
use super::{evidence::Excerpt, *};

pub(crate) const TOOL: &str = "read_review_source";
pub(super) const MAX_READS: usize = 8;
const MAX_LINES: usize = 40;
const MAX_BYTES: usize = 4 << 10;

pub(super) type Saved = BTreeMap<usize, Excerpt>;

pub(super) fn definition() -> ToolDef {
    ToolDef {
        name: TOOL.into(),
        description: "Read tracked source related to a finding at the same version as a changed excerpt. Choose a workspace-relative path and up to 40 source lines. Cite the returned read number and a source line in the finding's supporting array.".into(),
        schema: Json::parse(
            r#"{"type":"object","properties":{"path":{"type":"string"},"excerpt":{"type":"integer","minimum":1,"description":"One-based changed excerpt selecting the source version"},"first":{"type":"integer","minimum":1},"last":{"type":"integer","minimum":1}},"required":["path","excerpt","first","last"]}"#,
        ).unwrap(),
    }
}

fn item(read: usize, excerpt: &Excerpt) -> Json {
    Json::object([("read", number(read)), ("source", excerpt.json())])
}

fn parse(item: &Json) -> Option<(usize, Excerpt)> {
    let read = index(item, "read")?;
    (read <= MAX_READS).then_some(())?;
    let excerpt = Excerpt::decode(item.get("source")?)?;
    Some((read, excerpt))
}

pub(super) fn encode(sources: &Saved) -> Json {
    Json::Array(
        sources
            .iter()
            .map(|(&read, excerpt)| item(read, excerpt))
            .collect(),
    )
}

pub(super) fn decode(data: &Json) -> Option<Saved> {
    data.as_array()?.iter().map(parse).collect()
}

pub(super) fn saved(chat: &AgentChat, rows: &[Message], review: &str) -> Saved {
    rows.iter().filter_map(|message| {
        if !matches!(&message.role, Role::Tool(tool) if tool.call.name == TOOL && tool.status == ToolStatus::Done) {
            return None;
        }
        let stored = Json::parse(&chat.read_body(message).ok()?)?;
        (stored.get("review")?.as_str()? == review).then_some(())?;
        parse(&stored)
    }).collect()
}

pub(super) struct Reader<'a> {
    pub review: &'a str,
    pub root: &'a Path,
    pub git_path: Option<&'a str>,
    pub shell: &'a Shell,
    pub cancel: &'a Cancel,
    pub evidence: &'a Evidence,
    pub sources: Saved,
}

impl Reader<'_> {
    pub fn read(&mut self, call: &ai::ToolCall) -> Result<String, String> {
        let args = ToolArgs::parse(call);
        let invalid = || t!("agent-review-source-args").to_owned();
        let path = files::relative(&args.string("path").ok_or_else(invalid)?)?;
        let first = index(&args.0, "first").ok_or_else(invalid)?;
        let last = index(&args.0, "last").ok_or_else(invalid)?;
        if last < first || last - first >= MAX_LINES || path == Path::new(".") {
            return Err(invalid());
        }
        let anchor = index(&args.0, "excerpt")
            .and_then(|i| self.evidence.excerpts.get(i - 1))
            .ok_or_else(invalid)?;
        if let Some((&read, source)) = self.sources.iter().find(|(_, source)| {
            source.version == anchor.version
                && Path::new(&source.path) == path
                && source.first == first
                && source.last == last
        }) {
            return Ok(self.record(read, source));
        }
        let read = self.sources.keys().next_back().copied().unwrap_or_default() + 1;
        if read > MAX_READS {
            return Err(t!("agent-review-source-limit").to_owned());
        }
        let git = Git::find_with(self.shell, self.git_path).map_err(|error| error.to_string())?;
        let source =
            evidence::related_source(self.root, &git, self.cancel, &path, anchor, first..=last)?;
        let record = self.record(read, &source);
        if record.len() > MAX_BYTES {
            return Err(t!("agent-review-source-large").to_owned());
        }
        self.sources.insert(read, source);
        Ok(record)
    }

    fn record(&self, read: usize, excerpt: &Excerpt) -> String {
        let Json::Object(mut value) = item(read, excerpt) else {
            unreachable!()
        };
        value.insert("review".into(), string(self.review));
        Json::Object(value).compact()
    }
}

pub(super) fn preview(text: &str) -> Option<(String, String, &'static str)> {
    let (_, excerpt) = parse(&Json::parse(text)?)?;
    let heading = format!(
        "{}:{}–{} · {}",
        excerpt.path,
        excerpt.first,
        excerpt.last,
        evidence::version_label(&excerpt.version)
    );
    Some((heading, excerpt.text, winc_syntax::detect(&excerpt.path).id))
}
