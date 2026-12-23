//! User preferences for planning and child execution, shared by the desktop and CLI.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
/// When a turn gets a progress checklist.
pub enum Planning {
    /// Disable this feature.
    Off,
    #[default]
    /// Use task complexity to decide.
    Auto,
    /// Start a checklist on every task.
    Always,
}

impl Planning {
    /// Available choices in settings order.
    pub const ALL: [Self; 3] = [Self::Off, Self::Auto, Self::Always];

    /// Stable configuration value.
    pub fn key(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Auto => "auto",
            Self::Always => "always",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
/// How a parent task may start children.
pub enum Delegation {
    /// Disable this feature.
    Off,
    /// Only delegate on explicit request.
    Manual,
    #[default]
    /// Use task complexity to decide.
    Auto,
    /// Split medium tasks as well as complex ones.
    Eager,
}

impl Delegation {
    /// Available choices in settings order.
    pub const ALL: [Self; 4] = [Self::Off, Self::Manual, Self::Auto, Self::Eager];

    /// Stable configuration value.
    pub fn key(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Manual => "manual",
            Self::Auto => "auto",
            Self::Eager => "eager",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
/// User overrides for automatic collaboration.
pub struct AgentOptions {
    /// Checklist policy.
    pub planning: Option<Planning>,
    /// Child scheduling policy.
    pub delegation: Option<Delegation>,
    /// Maximum simultaneous children.
    pub parallel: Option<u64>,
    /// Independently review changes on complex tasks.
    pub review_changes: Option<bool>,
    /// Additional attempts for a transient child request failure.
    pub retries: Option<u64>,
}

impl AgentOptions {
    /// Allowed parallelism.
    pub const PARALLEL_RANGE: std::ops::RangeInclusive<f32> = 1.0..=8.0;
    /// Allowed retry count.
    pub const RETRY_RANGE: std::ops::RangeInclusive<f32> = 0.0..=3.0;

    /// Effective number of worker slots.
    pub fn parallel(self) -> usize {
        self.parallel.unwrap_or(4).clamp(1, 8) as usize
    }

    /// Effective retry allowance per child request.
    pub fn retries(self) -> usize {
        self.retries.unwrap_or(1).min(3) as usize
    }
}
