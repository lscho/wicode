//! Model-specific thinking controls and the values that can be sent on each protocol.
use super::AiProtocol;
use std::collections::BTreeMap;
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, PartialOrd, Ord)]
/// A named thinking option. Its wire representation depends on the protocol.
pub enum ThinkingLevel {
    /// Let the service use its own default.
    #[default]
    Default,
    /// Explicitly turn off thinking.
    Off,
    /// Suppress thinking before the first tool call.
    BetweenTools,
    /// Enable thinking with the service's default depth.
    On,
    /// The smallest named effort.
    Minimal,
    /// Low effort.
    Low,
    /// Medium effort.
    Medium,
    /// High effort.
    High,
    /// Extra-high effort.
    XHigh,
    /// Maximum effort.
    Max,
    /// An ultra effort explicitly advertised by a compatible service.
    Ultra,
}

impl ThinkingLevel {
    /// Canonical display order.
    pub const ALL: [Self; 11] = [
        Self::Default,
        Self::Off,
        Self::BetweenTools,
        Self::On,
        Self::Minimal,
        Self::Low,
        Self::Medium,
        Self::High,
        Self::XHigh,
        Self::Max,
        Self::Ultra,
    ];

    /// Name used in preferences and capability settings.
    pub fn key(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Off => "off",
            Self::BetweenTools => "between_tools",
            Self::On => "on",
            Self::Minimal => "minimal",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::XHigh => "xhigh",
            Self::Max => "max",
            Self::Ultra => "ultra",
        }
    }

    /// Parse a named option, including the API spelling of `off`.
    pub fn from_key(key: &str) -> Option<Self> {
        let key = if key == "none" { "off" } else { key };
        Self::ALL.into_iter().find(|level| level.key() == key)
    }

    /// Wire value for APIs that accept named reasoning efforts.
    pub fn effort(self) -> Option<&'static str> {
        match self {
            Self::Default | Self::BetweenTools | Self::On => None,
            Self::Off => Some("none"),
            level => Some(level.key()),
        }
    }

    /// Older configurations called omission "off".
    pub fn legacy(self) -> Self {
        if self == Self::Off {
            Self::Default
        } else {
            self
        }
    }
}

/// Encoding selected for a model by discovery or an explicit override.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThinkingKind {
    /// This model has no configurable thinking options.
    #[default]
    None,
    /// A named effort for Chat Completions or Responses.
    Effort,
    /// Claude adaptive thinking with an optional effort.
    Adaptive,
    /// Claude manual token budget.
    Budget,
    /// Gemini Interactions thinking level.
    Level,
    /// A Boolean `enable_thinking` field in Chat Completions.
    Toggle,
}

impl ThinkingKind {
    /// Whether the request protocol has an encoder for these controls.
    pub fn supports(self, protocol: AiProtocol) -> bool {
        match self {
            Self::None => true,
            Self::Effort => matches!(
                protocol,
                AiProtocol::ChatCompletions | AiProtocol::Responses
            ),
            Self::Adaptive | Self::Budget => protocol == AiProtocol::Messages,
            Self::Level => protocol == AiProtocol::Interactions,
            Self::Toggle => protocol == AiProtocol::ChatCompletions,
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Effort => "effort",
            Self::Adaptive => "adaptive",
            Self::Budget => "budget",
            Self::Level => "level",
            Self::Toggle => "toggle",
        }
    }

    fn accepts(self, level: ThinkingLevel) -> bool {
        use ThinkingLevel::{BetweenTools, High, Low, Max, Medium, Minimal, Off, On, Ultra, XHigh};
        match self {
            Self::None => false,
            Self::Effort => matches!(
                level,
                Off | Minimal | Low | Medium | High | XHigh | Max | Ultra
            ),
            Self::Adaptive => matches!(
                level,
                Off | BetweenTools | On | Low | Medium | High | XHigh | Max | Ultra
            ),
            Self::Budget => matches!(level, Off | Minimal | Low | Medium | High | XHigh | Max),
            Self::Level => matches!(level, Minimal | Low | Medium | High | XHigh),
            Self::Toggle => matches!(level, Off | On),
        }
    }
}

/// An explicit, validated setting ready for a protocol adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThinkingRequest {
    /// Set a reasoning effort.
    Effort(ThinkingLevel),
    /// Select an adaptive thinking mode and effort.
    Adaptive(ThinkingLevel),
    /// Enable thinking with a fixed budget, or explicitly disable it.
    Budget(Option<u32>),
    /// Set a Gemini thinking level.
    Level(ThinkingLevel),
    /// Toggle thinking on a compatible Chat Completions service.
    Toggle(bool),
}

/// Available controls for one model. The service default is always available.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModelThinking {
    /// The request encoding for this model.
    pub kind: ThinkingKind,
    options: BTreeMap<ThinkingLevel, Option<u32>>,
}

impl ModelThinking {
    /// Build capabilities from named options advertised by a model.
    pub fn named(kind: ThinkingKind, levels: impl IntoIterator<Item = ThinkingLevel>) -> Self {
        Self {
            kind,
            options: levels
                .into_iter()
                .filter(|level| kind.accepts(*level))
                .map(|level| (level, None))
                .collect(),
        }
    }

    /// Offer default manual token budgets for a model that accepts them.
    pub fn manual_budget(can_disable: bool) -> Self {
        use ThinkingLevel::{High, Low, Medium, Off};
        let mut options =
            BTreeMap::from([(Low, Some(2048)), (Medium, Some(8192)), (High, Some(16384))]);
        if can_disable {
            options.insert(Off, None);
        }
        Self {
            kind: ThinkingKind::Budget,
            options,
        }
    }

    /// Choices in display order, starting with the service default.
    pub fn levels(&self) -> impl Iterator<Item = ThinkingLevel> + '_ {
        std::iter::once(ThinkingLevel::Default).chain(self.options.keys().copied())
    }

    /// Fall back to the service default when a preference is unavailable.
    pub fn resolve(&self, level: ThinkingLevel) -> ThinkingLevel {
        if self.options.contains_key(&level) {
            level
        } else {
            ThinkingLevel::Default
        }
    }

    /// Encode a supported explicit choice for the request adapter.
    pub fn request(&self, level: ThinkingLevel) -> Option<ThinkingRequest> {
        let budget = *self.options.get(&level)?;
        Some(match self.kind {
            ThinkingKind::None => return None,
            ThinkingKind::Effort => ThinkingRequest::Effort(level),
            ThinkingKind::Adaptive => ThinkingRequest::Adaptive(level),
            ThinkingKind::Budget => ThinkingRequest::Budget(budget),
            ThinkingKind::Level => ThinkingRequest::Level(level),
            ThinkingKind::Toggle => ThinkingRequest::Toggle(level == ThinkingLevel::On),
        })
    }

    /// Settings syntax, such as `effort: low,high,xhigh` or `budget: off,low=2048`.
    pub fn parse(text: &str, protocol: AiProtocol) -> Option<Self> {
        if text == "none" {
            return Some(Self::default());
        }
        let (kind, levels) = text.split_once(':')?;
        let kind = [
            ThinkingKind::Effort,
            ThinkingKind::Adaptive,
            ThinkingKind::Budget,
            ThinkingKind::Level,
            ThinkingKind::Toggle,
        ]
        .into_iter()
        .find(|value| value.key() == kind.trim() && value.supports(protocol))?;
        let mut options = BTreeMap::new();
        for option in levels.split(',') {
            let (key, budget) = option
                .split_once('=')
                .map_or((option, None), |(k, v)| (k, Some(v)));
            let level = ThinkingLevel::from_key(key.trim())?;
            if !kind.accepts(level) {
                return None;
            }
            let budget = match (kind, level, budget) {
                (ThinkingKind::Budget, level, Some(n)) if level != ThinkingLevel::Off => Some(
                    n.trim()
                        .parse::<u32>()
                        .ok()
                        .filter(|n| (1024..=u32::MAX - 1024).contains(n))?,
                ),
                (ThinkingKind::Budget, level, _) if level != ThinkingLevel::Off => return None,
                (_, _, None) => None,
                _ => return None,
            };
            if options.insert(level, budget).is_some() {
                return None;
            }
        }
        Some(Self { kind, options })
    }

    pub(super) fn legacy(protocol: AiProtocol) -> Self {
        use ThinkingLevel::{High, Low, Medium};
        match protocol {
            AiProtocol::ChatCompletions | AiProtocol::Responses => {
                Self::named(ThinkingKind::Effort, [Low, Medium, High])
            }
            AiProtocol::Messages => Self::manual_budget(false),
            AiProtocol::Interactions => Self::named(ThinkingKind::Level, [Low, Medium, High]),
        }
    }

    /// Defaults for recognizable IDs on compatible services whose catalog only lists IDs.
    pub fn known(protocol: AiProtocol, model: &str) -> Option<Self> {
        use ThinkingLevel::{BetweenTools, High, Low, Max, Medium, Minimal, Off, XHigh};
        // Gateways may prefix the ID with a namespace. This lookup never changes the wire ID.
        let model = model.rsplit_once('/').map_or(model, |(_, name)| name);
        let model = model.trim().to_ascii_lowercase();
        let model = model.as_str();
        // Ignore dated snapshots without accidentally matching chat or audio variants.
        let date = model.len().saturating_sub(11);
        let model = if is_date_suffix(model.as_bytes().get(date..).unwrap_or_default()) {
            &model[..date]
        } else {
            model
                .rsplit_once('-')
                .filter(|(_, version)| {
                    model.starts_with("claude-")
                        && version.len() == 8
                        && version.bytes().all(|byte| byte.is_ascii_digit())
                })
                .map_or(model, |(name, _)| name)
        };
        if matches!(
            model,
            "deepseek-flash"
                | "deepseek-v4-flash"
                | "deepseek-v4-flash-vision-exp"
                | "deepseek-v4.1-flash"
                | "deepseek-v4.1-flash-1017"
                | "deepseek-v4-pro"
        ) {
            let kind = match protocol {
                AiProtocol::ChatCompletions | AiProtocol::Responses => ThinkingKind::Effort,
                AiProtocol::Messages => ThinkingKind::Adaptive,
                AiProtocol::Interactions => return None,
            };
            return Some(Self::named(kind, [Off, Low, High, Max]));
        }
        let basic = [Low, Medium, High];
        let levels: &[ThinkingLevel] = match protocol {
            AiProtocol::ChatCompletions | AiProtocol::Responses => match model {
                "gpt-6.2-astra" | "gpt-6.2-sol" | "gpt-6.1-sol" | "gpt-6-astra" => {
                    &[Low, Medium, High, XHigh, Max]
                }
                "gpt-6.1-terra" | "gpt-6-sol" | "gpt-6-luna" | "gpt-5.6-sol" | "gpt-5.6-terra"
                | "gpt-5.6-luna" => &[Off, Low, Medium, High, XHigh, Max],
                "gpt-5.5" | "gpt-5.4" | "gpt-5.4-mini" | "gpt-5.4-nano" | "gpt-5.2" => {
                    &[Off, Low, Medium, High, XHigh]
                }
                "gpt-5.1" => &[Off, Low, Medium, High],
                "gpt-5" | "gpt-5-mini" | "gpt-5-nano" => &[Minimal, Low, Medium, High],
                "o1" | "o3" | "o3-mini" | "o4-mini" => &basic,
                "gpt-4.1" | "gpt-4.1-mini" | "gpt-4.1-nano" | "gpt-4o" | "gpt-4o-mini"
                | "gpt-3.5-turbo" => &[],
                _ => return None,
            },
            AiProtocol::Messages => {
                let levels: &[ThinkingLevel] = match model {
                    "claude-opus-5-5" | "claude-fable-5-2" | "claude-mythos-5-2"
                    | "claude-fable-5-1" | "claude-mythos-5-1" | "claude-fable-5"
                    | "claude-mythos-5" => &[Low, Medium, High, XHigh, Max],
                    "claude-sonnet-5-5" => &[BetweenTools, Low, Medium, High, XHigh, Max],
                    "claude-haiku-5-5" | "claude-opus-5" | "claude-sonnet-5"
                    | "claude-opus-4-8" | "claude-opus-4-7" => {
                        &[Off, Low, Medium, High, XHigh, Max]
                    }
                    "claude-opus-4-6" => &[Off, Low, Medium, High, Max],
                    "claude-sonnet-4-6" => &[Off, Low, Medium, High, Max],
                    "claude-sonnet-4-5" | "claude-haiku-4-5" | "claude-opus-4-5"
                    | "claude-opus-4-1" | "claude-opus-4-0" | "claude-sonnet-4-0"
                    | "claude-3-7-sonnet" => return Some(Self::manual_budget(true)),
                    _ => return None,
                };
                return Some(Self::named(ThinkingKind::Adaptive, levels.iter().copied()));
            }
            AiProtocol::Interactions => {
                let levels: &[ThinkingLevel] = match model {
                    "gemini-4-hydrogen" | "gemini-4-neon" => &[Low, Medium, High, XHigh],
                    "gemini-4-carbon"
                    | "gemini-4-argon"
                    | "gemini-3.8-flash"
                    | "gemini-3.1-pro-preview"
                    | "gemini-2.5-flash-lite" => &basic,
                    "gemini-3.6-flash"
                    | "gemini-3.5-flash-lite"
                    | "gemini-3.1-flash-lite"
                    | "gemini-3-flash-preview" => &[Minimal, Low, Medium, High],
                    "gemini-3-pro-preview" => &[Low, High],
                    _ => return None,
                };
                return Some(Self::named(ThinkingKind::Level, levels.iter().copied()));
            }
        };
        Some(Self::named(ThinkingKind::Effort, levels.iter().copied()))
    }
}

fn is_date_suffix(bytes: &[u8]) -> bool {
    matches!(bytes, [b'-', _, _, _, _, b'-', _, _, b'-', _, _])
        && bytes
            .iter()
            .enumerate()
            .all(|(i, b)| matches!(i, 0 | 5 | 8) || b.is_ascii_digit())
}

impl fmt::Display for ModelThinking {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.options.is_empty() {
            return f.write_str("none");
        }
        write!(f, "{}: ", self.kind.key())?;
        for (index, (level, budget)) in self.options.iter().enumerate() {
            if index > 0 {
                f.write_str(", ")?;
            }
            f.write_str(level.key())?;
            if let Some(budget) = budget {
                write!(f, "={budget}")?;
            }
        }
        Ok(())
    }
}
