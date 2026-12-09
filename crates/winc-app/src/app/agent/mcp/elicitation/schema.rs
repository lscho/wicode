//! The flat schema shared by MCP form validation and the editor.
use crate::app::agent::review;
use regex::{Regex, RegexBuilder};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use winc_config::Json;
use winc_i18n::t;

const MAX_SCHEMA: usize = 32 << 10;
const MAX_ANSWER: usize = 24 << 10;

#[derive(Debug)]
pub(crate) struct Form {
    pub(crate) fields: Vec<Field>,
}

#[derive(Debug)]
pub(crate) struct Field {
    pub(crate) key: String,
    pub(crate) title: String,
    pub(crate) description: String,
    pub(crate) required: bool,
    pub(crate) default: Option<Json>,
    kind: Kind,
}

#[derive(Debug)]
enum Kind {
    Text {
        length: Limits<usize>,
        pattern: Option<Regex>,
        format: Option<Format>,
    },
    Number {
        integer: bool,
        range: Limits<f64>,
    },
    Boolean,
    Select {
        options: Vec<Choice>,
        count: Option<Limits<usize>>,
    },
}

#[derive(Debug)]
struct Limits<T> {
    min: Option<T>,
    max: Option<T>,
}

impl<T: Copy + PartialOrd + ToString> Limits<T> {
    fn read(
        schema: &Json,
        min: &str,
        max: &str,
        parse: impl Fn(&Json) -> Option<T>,
    ) -> Option<Self> {
        let min = optional(schema, min, &parse)?;
        let max = optional(schema, max, &parse)?;
        if min.zip(max).is_some_and(|(a, b)| a > b) {
            return None;
        }
        Some(Self { min, max })
    }

    fn allows(&self, value: T) -> bool {
        self.min.is_none_or(|min| value >= min) && self.max.is_none_or(|max| value <= max)
    }

    fn hint(&self) -> Option<String> {
        match (self.min, self.max) {
            (Some(min), Some(max)) => Some(format!("{}–{}", min.to_string(), max.to_string())),
            (Some(min), None) => Some(format!("≥ {}", min.to_string())),
            (None, Some(max)) => Some(format!("≤ {}", max.to_string())),
            (None, None) => None,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Choice {
    pub(crate) title: String,
    value: String,
}

#[derive(Debug, Clone, Copy)]
enum Format {
    Email,
    Uri,
    Date,
    DateTime,
}

impl Format {
    fn parse(json: &Json) -> Option<Self> {
        match json.as_str()? {
            "email" => Some(Self::Email),
            "uri" => Some(Self::Uri),
            "date" => Some(Self::Date),
            "date-time" => Some(Self::DateTime),
            _ => None,
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Self::Email => "email",
            Self::Uri => "URI",
            Self::Date => "YYYY-MM-DD",
            Self::DateTime => "RFC 3339",
        }
    }

    fn allows(self, value: &str) -> bool {
        match self {
            Self::Email => value.rsplit_once('@').is_some_and(|(name, host)| {
                !name.is_empty()
                    && !host.is_empty()
                    && !host.starts_with('.')
                    && !host.ends_with('.')
                    && !value.chars().any(|c| c.is_whitespace() || c.is_control())
            }),
            Self::Uri => value.split_once(':').is_some_and(|(scheme, rest)| {
                scheme.starts_with(|c: char| c.is_ascii_alphabetic())
                    && scheme
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b))
                    && !rest.chars().any(|c| c.is_whitespace() || c.is_control())
            }),
            Self::Date => date(value),
            Self::DateTime => value
                .split_once(['T', 't'])
                .is_some_and(|(day, time)| date(day) && clock(time)),
        }
    }
}

fn decimal(value: &str, length: usize) -> Option<u16> {
    (value.len() == length && value.bytes().all(|b| b.is_ascii_digit()))
        .then(|| value.parse().ok())
        .flatten()
}

fn date(value: &str) -> bool {
    let mut parts = value.split('-');
    let (Some(year), Some(month), Some(day), None) = (
        parts.next().and_then(|p| decimal(p, 4)),
        parts.next().and_then(|p| decimal(p, 2)),
        parts.next().and_then(|p| decimal(p, 2)),
        parts.next(),
    ) else {
        return false;
    };
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        2 => {
            if leap {
                29
            } else {
                28
            }
        }
        4 | 6 | 9 | 11 => 30,
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        _ => 0,
    };
    (1..=days).contains(&day)
}

fn clock(value: &str) -> bool {
    fn hour_minute(value: &str) -> bool {
        value.split_once(':').is_some_and(|(hour, minute)| {
            decimal(hour, 2).is_some_and(|n| n < 24) && decimal(minute, 2).is_some_and(|n| n < 60)
        })
    }
    let time = if let Some(time) = value.strip_suffix(['Z', 'z']) {
        time
    } else if let Some((time, zone)) = value.split_once(['+', '-']).filter(|(_, z)| hour_minute(z))
    {
        let _ = zone;
        time
    } else {
        return false;
    };
    time.rsplit_once(':').is_some_and(|(hm, second)| {
        let integer = second.split_once('.').map_or(Some(second), |(sec, frac)| {
            (!frac.is_empty() && frac.bytes().all(|b| b.is_ascii_digit())).then_some(sec)
        });
        hour_minute(hm) && integer.and_then(|n| decimal(n, 2)).is_some_and(|n| n <= 60)
    })
}

fn optional<'a, T>(
    schema: &'a Json,
    key: &str,
    parse: impl FnOnce(&'a Json) -> Option<T>,
) -> Option<Option<T>> {
    match schema.get(key) {
        Some(value) => Some(Some(parse(value)?)),
        None => Some(None),
    }
}

fn size(value: &Json) -> Option<usize> {
    let n = value.as_number()?;
    (n.is_finite() && n.fract() == 0.0 && n >= 0.0 && n <= u32::MAX as f64).then_some(n as usize)
}

fn choices(schema: &Json, mapped_key: &str) -> Option<Vec<Choice>> {
    let mut unique = BTreeSet::new();
    let mut result = Vec::new();
    if let Some(values) = schema.get("enum") {
        let labels = schema
            .get("enumNames")
            .and_then(Json::as_array)
            .unwrap_or_default();
        for (i, value) in values.as_array()?.iter().enumerate() {
            let value = value.as_str()?;
            unique.insert(value).then_some(())?;
            let title = labels.get(i).and_then(Json::as_str).unwrap_or(value);
            result.push(Choice {
                title: title.into(),
                value: value.into(),
            });
        }
    } else {
        for entry in schema.get(mapped_key)?.as_array()? {
            let value = entry.get("const")?.as_str()?;
            unique.insert(value).then_some(())?;
            result.push(Choice {
                title: entry
                    .get("title")
                    .and_then(Json::as_str)
                    .unwrap_or(value)
                    .into(),
                value: value.into(),
            });
        }
    }
    (!result.is_empty()).then_some(result)
}

impl Kind {
    fn parse(schema: &Json) -> Option<Self> {
        match schema.get("type")?.as_str()? {
            "string" if schema.get("enum").is_some() || schema.get("oneOf").is_some() => {
                Some(Self::Select {
                    options: choices(schema, "oneOf")?,
                    count: None,
                })
            }
            "string" => Some(Self::Text {
                length: Limits::read(schema, "minLength", "maxLength", size)?,
                pattern: optional(schema, "pattern", |v| {
                    RegexBuilder::new(v.as_str()?)
                        .size_limit(1 << 20)
                        .build()
                        .ok()
                })?,
                format: optional(schema, "format", Format::parse)?,
            }),
            other @ ("number" | "integer") => Some(Self::Number {
                integer: other == "integer",
                range: Limits::read(schema, "minimum", "maximum", |v| {
                    v.as_number().filter(|n| n.is_finite())
                })?,
            }),
            "boolean" => Some(Self::Boolean),
            "array" => Some(Self::Select {
                options: choices(schema.get("items")?, "anyOf")?,
                count: Some(Limits::read(schema, "minItems", "maxItems", size)?),
            }),
            _ => None,
        }
    }

    fn allows(&self, value: &Json) -> bool {
        match self {
            Self::Text {
                length,
                pattern,
                format,
            } => value.as_str().is_some_and(|text| {
                length.allows(text.chars().count())
                    && pattern.as_ref().is_none_or(|regex| regex.is_match(text))
                    && format.is_none_or(|f| f.allows(text))
            }),
            Self::Number { integer, range } => value.as_number().is_some_and(|n| {
                n.is_finite() && (!integer || n.fract() == 0.0) && range.allows(n)
            }),
            Self::Boolean => value.as_bool().is_some(),
            Self::Select { options, count } => {
                let matches = |item: &Json| {
                    item.as_str()
                        .is_some_and(|s| options.iter().any(|c| c.value == s))
                };
                match count {
                    None => matches(value),
                    Some(count) => value.as_array().is_some_and(|values| {
                        let mut unique = BTreeSet::new();
                        count.allows(values.len())
                            && values
                                .iter()
                                .all(|item| matches(item) && unique.insert(item.as_str()))
                    }),
                }
            }
        }
    }

    fn hint(&self) -> String {
        match self {
            Self::Text {
                length,
                pattern,
                format,
            } => [
                Some(t!("agent-form-text").to_owned()),
                length.hint(),
                format.map(|f| f.hint().to_owned()),
                pattern.as_ref().map(|p| p.as_str().to_owned()),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · "),
            Self::Number { integer, range } => {
                let label = if *integer {
                    t!("agent-form-integer")
                } else {
                    t!("agent-form-number")
                };
                range
                    .hint()
                    .map_or_else(|| label.to_owned(), |range| format!("{label} · {range}"))
            }
            Self::Boolean => "true / false".into(),
            Self::Select { count: None, .. } => t!("agent-form-one-choice").to_owned(),
            Self::Select {
                count: Some(count), ..
            } => {
                let label = t!("agent-form-many-choices");
                count
                    .hint()
                    .map_or_else(|| label.to_owned(), |count| format!("{label} · {count}"))
            }
        }
    }
}

impl Field {
    pub(crate) fn hint(&self) -> String {
        if self.required {
            format!("{} · {}", t!("agent-form-required"), self.kind.hint())
        } else {
            self.kind.hint()
        }
    }

    pub(crate) fn choices(&self) -> Vec<Choice> {
        match &self.kind {
            Kind::Boolean => vec![
                Choice {
                    title: t!("agent-form-true").to_owned(),
                    value: "true".into(),
                },
                Choice {
                    title: t!("agent-form-false").to_owned(),
                    value: "false".into(),
                },
            ],
            Kind::Select { options, .. } => options.clone(),
            _ => Vec::new(),
        }
    }

    pub(crate) fn selected(&self, choice: &Choice, input: &str) -> bool {
        if matches!(self.kind, Kind::Select { count: Some(_), .. }) {
            Json::parse(input)
                .and_then(|value| {
                    Some(
                        value
                            .as_array()?
                            .iter()
                            .any(|item| item.as_str() == Some(&choice.value)),
                    )
                })
                .unwrap_or(false)
        } else {
            input == choice.value
        }
    }

    pub(super) fn choose(&self, choice: Choice, input: &str) -> String {
        if let Kind::Select { count: Some(_), .. } = self.kind {
            let mut values = match Json::parse(input) {
                Some(Json::Array(values)) => values,
                _ => Vec::new(),
            };
            if let Some(index) = values
                .iter()
                .position(|item| item.as_str() == Some(&choice.value))
            {
                values.remove(index);
            } else {
                values.push(Json::String(choice.value));
            }
            Json::Array(values).compact()
        } else {
            choice.value
        }
    }

    pub(super) fn draft(&self, value: &Json) -> String {
        value
            .as_str()
            .map_or_else(|| value.compact(), str::to_owned)
    }

    pub(super) fn read(&self, input: &str) -> Result<Option<Json>, String> {
        if input.is_empty() && !self.required {
            return Ok(None);
        }
        if input.len() > MAX_ANSWER {
            return Err(self.validation_error());
        }
        let value = match self.kind {
            Kind::Text { .. } | Kind::Select { count: None, .. } => {
                Some(Json::String(input.into()))
            }
            _ => Json::parse(input),
        };
        value
            .filter(|value| self.kind.allows(value))
            .map(Some)
            .ok_or_else(|| self.validation_error())
    }

    fn validation_error(&self) -> String {
        t!(
            "agent-form-invalid-field",
            field = self.title.as_str(),
            hint = self.hint()
        )
    }
}

impl Form {
    pub(super) fn parse(schema: &Json) -> Option<Self> {
        if schema.get("type")?.as_str()? != "object" || schema.compact().len() > MAX_SCHEMA {
            return None;
        }
        let properties = schema.get("properties")?.as_object()?;
        let required = optional(schema, "required", |v| {
            v.as_array()?
                .iter()
                .map(Json::as_str)
                .collect::<Option<BTreeSet<_>>>()
        })?
        .unwrap_or_default();
        if required.iter().any(|key| !properties.contains_key(*key)) {
            return None;
        }
        let fields = properties
            .iter()
            .map(|(key, value)| {
                let kind = Kind::parse(value)?;
                Some(Field {
                    key: key.clone(),
                    title: value
                        .get("title")
                        .and_then(Json::as_str)
                        .unwrap_or(key)
                        .into(),
                    description: value
                        .get("description")
                        .and_then(Json::as_str)
                        .unwrap_or_default()
                        .into(),
                    required: required.contains(key.as_str()),
                    default: value
                        .get("default")
                        .filter(|value| kind.allows(value))
                        .cloned(),
                    kind,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self { fields })
    }

    pub(super) fn payload(&self, input: &str) -> Result<Json, String> {
        let value = (input.len() <= MAX_ANSWER)
            .then(|| Json::parse(input))
            .flatten()
            .ok_or(t!("agent-form-json"))?;
        let object = value.as_object().ok_or(t!("agent-form-json"))?;
        if let Some(key) = object
            .keys()
            .find(|key| !self.fields.iter().any(|field| field.key == **key))
        {
            return Err(t!("agent-form-unknown-field", field = key.as_str()));
        }
        for field in &self.fields {
            match object.get(&field.key) {
                Some(value) if field.kind.allows(value) => {}
                None if !field.required => {}
                _ => return Err(field.validation_error()),
            }
        }
        Ok(value)
    }

    pub(super) fn defaults(&self, show_required: bool) -> BTreeMap<String, Json> {
        self.fields
            .iter()
            .filter_map(|field| {
                let value = field
                    .default
                    .clone()
                    .or_else(|| (field.required && show_required).then_some(Json::Null))?;
                Some((field.key.clone(), value))
            })
            .collect()
    }

    pub(crate) fn description(&self) -> String {
        let mut output = String::new();
        for field in &self.fields {
            let _ = writeln!(
                output,
                "**{}** · `{}` · {}",
                review::plain(&field.title),
                field.key.replace('`', "'"),
                review::plain(&field.hint())
            );
            if !field.description.trim().is_empty() {
                let _ = writeln!(output, "\n{}", review::plain(&field.description));
            }
            if let Kind::Select { options, .. } = &field.kind {
                let choices = options
                    .iter()
                    .map(|choice| {
                        format!(
                            "{} · `{}`",
                            review::plain(&choice.title),
                            choice.value.replace('`', "'")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                let _ = writeln!(output, "\n{choices}");
            }
            output.push('\n');
        }
        output
    }
}
