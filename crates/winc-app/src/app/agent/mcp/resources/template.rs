//! Expand the RFC 6570 templates returned by resources/templates/list.
use super::*;
use std::borrow::Cow;
use std::fmt::Write;

enum Part<'a> {
    Literal(&'a str),
    Expression(Operator<'a>, Vec<Variable<'a>>),
}

struct Operator<'a> {
    prefix: &'a str,
    separator: &'static str,
    named: bool,
    empty: &'static str,
    reserved: bool,
}

impl<'a> Operator<'a> {
    fn split(text: &'a str) -> (Self, &'a str) {
        let prefix = text
            .get(..1)
            .filter(|op| "+#./;?&".contains(op))
            .unwrap_or("");
        let (first, separator, named, empty, reserved) = match prefix {
            "+" => ("", ",", false, "", true),
            "#" => ("#", ",", false, "", true),
            "." => (".", ".", false, "", false),
            "/" => ("/", "/", false, "", false),
            ";" => (";", ";", true, "", false),
            "?" | "&" => (prefix, "&", true, "=", false),
            _ => ("", ",", false, "", false),
        };
        (
            Self {
                prefix: first,
                separator,
                named,
                empty,
                reserved,
            },
            &text[prefix.len()..],
        )
    }

    fn named(&self, name: &str, value: String) -> String {
        if !self.named {
            value
        } else if value.is_empty() {
            format!("{name}{}", self.empty)
        } else {
            format!("{name}={value}")
        }
    }
}

struct Variable<'a> {
    name: &'a str,
    prefix: Option<usize>,
    explode: bool,
}

impl<'a> Variable<'a> {
    fn parse(spec: &'a str) -> Option<Self> {
        let explode = spec.ends_with('*');
        let spec = spec.strip_suffix('*').unwrap_or(spec);
        let (name, prefix) = if let Some((name, length)) = spec.split_once(':') {
            if explode
                || length.starts_with('0')
                || length.is_empty()
                || length.len() > 4
                || !length.bytes().all(|b| b.is_ascii_digit())
            {
                return None;
            }
            (name, Some(length.parse().ok()?))
        } else {
            (spec, None)
        };
        name.split('.').all(valid_segment).then_some(Self {
            name,
            prefix,
            explode,
        })
    }

    fn expand(&self, value: &Json, operator: &Operator<'_>, into: &mut Vec<String>) -> Option<()> {
        let encode = |value: &str| percent_encode(value, operator.reserved);
        let render_named = |value| operator.named(self.name, value);
        match value {
            Json::Null => {}
            Json::Array(values) if self.prefix.is_none() => {
                let values = values
                    .iter()
                    .filter(|value| **value != Json::Null)
                    .map(|value| scalar(value).map(|value| encode(&value)))
                    .collect::<Option<Vec<_>>>()?;
                if self.explode {
                    into.extend(values.into_iter().map(render_named));
                } else if !values.is_empty() {
                    into.push(render_named(values.join(",")));
                }
            }
            Json::Object(values) if self.prefix.is_none() => {
                let pairs = values
                    .iter()
                    .filter(|(_, value)| **value != Json::Null)
                    .map(|(name, value)| Some((encode(name), encode(&scalar(value)?))))
                    .collect::<Option<Vec<_>>>()?;
                if self.explode {
                    into.extend(pairs.into_iter().map(|(name, value)| {
                        if operator.named {
                            operator.named(&name, value)
                        } else {
                            format!("{name}={value}")
                        }
                    }));
                } else if !pairs.is_empty() {
                    let pieces = pairs
                        .into_iter()
                        .flat_map(|(name, value)| [name, value])
                        .collect::<Vec<_>>();
                    into.push(render_named(pieces.join(",")));
                }
            }
            _ => {
                let value = scalar(value)?;
                let value = match self.prefix {
                    Some(limit) => prefix(&value, limit, operator.reserved),
                    None => &value,
                };
                into.push(render_named(encode(value)));
            }
        }
        Some(())
    }
}

fn scalar(value: &Json) -> Option<Cow<'_, str>> {
    match value {
        Json::String(value) => Some(Cow::Borrowed(value)),
        Json::Bool(_) | Json::Number(_) => Some(Cow::Owned(value.compact())),
        _ => None,
    }
}

fn octet(bytes: &[u8]) -> Option<u8> {
    let [b'%', high, low, ..] = bytes else {
        return None;
    };
    let high = char::from(*high).to_digit(16)?;
    let low = char::from(*low).to_digit(16)?;
    Some((high * 16 + low) as u8)
}

fn valid_segment(name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    let mut bytes = name.as_bytes();
    while let Some(&first) = bytes.first() {
        let n = if first.is_ascii_alphanumeric() || first == b'_' {
            1
        } else if octet(bytes).is_some() {
            3
        } else {
            return false;
        };
        bytes = &bytes[n..];
    }
    true
}

fn prefix(value: &str, limit: usize, reserved: bool) -> &str {
    let mut end = 0;
    for _ in 0..limit {
        let rest = &value[end..];
        if rest.is_empty() {
            break;
        }
        if reserved && let Some(first) = octet(rest.as_bytes()) {
            end += 3;
            let continuation = match first {
                0xc2..=0xdf => 1,
                0xe0..=0xef => 2,
                0xf0..=0xf4 => 3,
                _ => 0,
            };
            for _ in 0..continuation {
                if !octet(&value.as_bytes()[end..]).is_some_and(|b| (0x80..=0xbf).contains(&b)) {
                    break;
                }
                end += 3;
            }
        } else {
            end += rest.chars().next().unwrap().len_utf8();
        }
    }
    &value[..end]
}

fn percent_encode(value: &str, reserved: bool) -> String {
    let mut output = String::new();
    let mut bytes = value.as_bytes();
    while let Some(&byte) = bytes.first() {
        if reserved && octet(bytes).is_some() {
            output.push_str(std::str::from_utf8(&bytes[..3]).unwrap());
            bytes = &bytes[3..];
            continue;
        }
        if byte.is_ascii_alphanumeric()
            || b"-._~".contains(&byte)
            || reserved && b":/?#[]@!$&'()*+,;=".contains(&byte)
        {
            output.push(char::from(byte));
        } else {
            let _ = write!(output, "%{byte:02X}");
        }
        bytes = &bytes[1..];
    }
    output
}

fn parse(address: &str) -> Option<Vec<Part<'_>>> {
    let mut parts = Vec::new();
    let mut remaining = address;
    while let Some((literal, expression)) = remaining.split_once('{') {
        if literal.contains('}') {
            return None;
        }
        let (expression, tail) = expression.split_once('}')?;
        let (operator, names) = Operator::split(expression);
        let names = names
            .split(',')
            .map(Variable::parse)
            .collect::<Option<_>>()?;
        parts.push(Part::Literal(literal));
        parts.push(Part::Expression(operator, names));
        remaining = tail;
    }
    if remaining.contains('}') {
        return None;
    }
    parts.push(Part::Literal(remaining));
    Some(parts)
}

pub(super) fn parameters(address: &str) -> Option<Json> {
    let parts = parse(address)?;
    Some(Json::object(
        parts
            .iter()
            .flat_map(|part| {
                if let Part::Expression(_, names) = part {
                    names.as_slice()
                } else {
                    &[]
                }
            })
            .map(|variable| (variable.name, Json::Null)),
    ))
}

pub(super) fn expand(address: &str, input: &str) -> Result<String, String> {
    let invalid = || t!("agent-mcp-template-invalid").to_owned();
    if input.len() > FILE_LIMIT || !valid_uri(address, true) {
        return Err(invalid());
    }
    let data = Json::parse(input).ok_or_else(invalid)?;
    let values = data.as_object().ok_or_else(invalid)?;
    let mut unused: BTreeSet<_> = values.keys().map(String::as_str).collect();
    let mut uri = String::new();
    for part in parse(address).ok_or_else(invalid)? {
        match part {
            Part::Literal(literal) => uri.push_str(&percent_encode(literal, true)),
            Part::Expression(operator, variables) => {
                let mut expanded = Vec::new();
                for variable in variables {
                    if let Some(value) = values.get(variable.name) {
                        unused.remove(variable.name);
                        variable
                            .expand(value, &operator, &mut expanded)
                            .ok_or_else(invalid)?;
                    }
                }
                if !expanded.is_empty() {
                    uri.push_str(operator.prefix);
                    uri.push_str(&expanded.join(operator.separator));
                }
            }
        }
        if uri.len() > 2048 {
            return Err(t!("agent-mcp-template-uri").to_owned());
        }
    }
    if !unused.is_empty() {
        return Err(t!("agent-mcp-template-parameter").to_owned());
    }
    valid_uri(&uri, false)
        .then_some(uri)
        .ok_or_else(|| t!("agent-mcp-template-uri").to_owned())
}
