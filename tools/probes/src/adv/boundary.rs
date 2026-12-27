//! External decoding and validation boundary for ADV probe fixtures and recorded artifacts.
use nekos::Result;
use nekos::components::adv::{Catalog, Scope, turn_pages};
use nekos::components::error::Error as ComponentError;
use nekos::components::writing::{CheckedTurnDraft, TurnDraft};
use nekos::config::{BackendKind, Error as ConfigError};
use nekos_contracts::{Usage, backend::CacheStrategyKind, state::Unchecked};
use nekos_inference::types::{ContextWarning, ModelMetrics, StructuredRequest};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;
use uuid::Uuid;

#[derive(Debug)]
pub struct Checked;

mod sealed {
    use super::{Checked, CheckedTurn};
    use nekos_contracts::state::Unchecked;
    use serde::Deserialize;

    #[derive(Debug, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct RawFixture {
        pub(super) title: Option<String>,
        pub(super) scene: String,
        pub(super) viewpoint: Option<String>,
        pub(super) turns: Vec<FixtureTurn>,
    }

    #[derive(Debug, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct FixtureTurn {
        pub(super) turn: usize,
        pub(super) input: String,
        pub(super) narrative: String,
    }

    #[derive(Debug)]
    pub struct CheckedFixture {
        pub(super) title: Option<String>,
        pub(super) scene: String,
        pub(super) viewpoint: String,
        pub(super) turns: Vec<CheckedTurn>,
    }

    pub trait FixtureState {
        type Data: std::fmt::Debug;
    }

    impl FixtureState for Unchecked {
        type Data = RawFixture;
    }

    impl FixtureState for Checked {
        type Data = CheckedFixture;
    }
}

use sealed::{CheckedFixture, RawFixture};

/// Only a checked fixture can supply turns to ADV preparation, replay, or story export.
///
/// ```compile_fail
/// use nekos_tools::adv::AdvFixture;
/// let fixture: AdvFixture = serde_json::from_str("{}").unwrap();
/// let _ = fixture.turns();
/// ```
/// ```compile_fail
/// use nekos_tools::adv::{AdvFixture, Checked};
/// let _fixture: AdvFixture<Checked> = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug)]
pub struct AdvFixture<State: sealed::FixtureState = Unchecked> {
    data: State::Data,
}

#[derive(Debug)]
pub struct CheckedTurn {
    turn: usize,
    input: String,
    draft: CheckedTurnDraft,
}

impl CheckedTurn {
    pub fn turn(&self) -> usize {
        self.turn
    }

    pub fn input(&self) -> &str {
        &self.input
    }

    pub fn draft(&self) -> &CheckedTurnDraft {
        &self.draft
    }
}

impl<'de> Deserialize<'de> for AdvFixture {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        Ok(Self {
            data: RawFixture::deserialize(d)?,
        })
    }
}

impl AdvFixture {
    /// Validate an ADV probe fixture against the loaded background catalog and viewpoint.
    pub fn check(
        self,
        catalog: &Catalog,
        default_viewpoint: &str,
        require_title: bool,
    ) -> Result<AdvFixture<Checked>> {
        let invalid =
            |reason: String| -> nekos::Error { ComponentError::InvalidModelOutput(reason).into() };
        let raw = self.data;
        if let Some(title) = &raw.title
            && title.trim().is_empty()
        {
            return Err(invalid("fixture title must not be blank".into()));
        }
        if require_title && raw.title.is_none() {
            return Err(invalid(
                "fixture title is required when --emit-story is enabled".into(),
            ));
        }
        if raw.scene.trim().is_empty() {
            return Err(invalid("fixture scene must not be blank".into()));
        }
        if catalog.opening_background(Some(&raw.scene)).is_none() {
            return Err(invalid(format!(
                "fixture scene is not bound in background catalog: {}",
                raw.scene
            )));
        }
        let viewpoint = if let Some(viewpoint) = raw.viewpoint {
            if viewpoint.trim().is_empty() {
                return Err(invalid("fixture viewpoint must not be blank".into()));
            }
            viewpoint
        } else {
            if default_viewpoint.trim().is_empty() {
                return Err(invalid("default viewpoint must not be blank".into()));
            }
            default_viewpoint.to_owned()
        };
        if raw.turns.is_empty() {
            return Err(invalid("fixture turns must not be empty".into()));
        }
        let mut previous_turn = 0usize;
        let mut checked_turns = Vec::with_capacity(raw.turns.len());
        for turn in raw.turns {
            if turn.turn == 0 || turn.turn <= previous_turn {
                return Err(invalid(format!(
                    "fixture turn numbers must be >= 1 and strictly increasing (got {} after {previous_turn})",
                    turn.turn
                )));
            }
            previous_turn = turn.turn;
            let draft = TurnDraft::new(0, turn.narrative).check(&viewpoint)?;
            let (input_pages, pages) = turn_pages(&turn.input, &draft.narrative);
            if pages.len() <= input_pages {
                return Err(invalid(format!(
                    "fixture turn {} narrative produced no visible ADV pages",
                    turn.turn
                )));
            }
            checked_turns.push(CheckedTurn {
                turn: turn.turn,
                input: turn.input,
                draft,
            });
        }
        Ok(AdvFixture {
            data: CheckedFixture {
                title: raw.title,
                scene: raw.scene,
                viewpoint,
                turns: checked_turns,
            },
        })
    }
}

impl AdvFixture<Checked> {
    pub fn title(&self) -> Option<&str> {
        self.data.title.as_deref()
    }

    pub fn scene(&self) -> &str {
        &self.data.scene
    }

    pub fn viewpoint(&self) -> &str {
        &self.data.viewpoint
    }

    pub fn turns(&self) -> &[CheckedTurn] {
        &self.data.turns
    }
}

/// Complete explicit override for a probe client binding (`backend`, `model`, `effort`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientOverride {
    pub backend: BackendKind,
    pub model: String,
    pub effort: String,
}

impl ClientOverride {
    /// Require either all three flags (`--<prefix>backend`, `--<prefix>model`, `--<prefix>effort`)
    /// or none of them.
    pub fn parse(
        flag_prefix: &str,
        backend: Option<BackendKind>,
        model: Option<String>,
        effort: Option<String>,
    ) -> Result<Option<Self>> {
        match (backend, model, effort) {
            (None, None, None) => Ok(None),
            (Some(backend), Some(model), Some(effort)) => {
                if model.trim().is_empty() || effort.trim().is_empty() {
                    return Err(ConfigError::InvalidConfiguration(format!(
                        "--{flag_prefix}model and --{flag_prefix}effort must not be blank"
                    ))
                    .into());
                }
                Ok(Some(Self {
                    backend,
                    model,
                    effort,
                }))
            }
            _ => Err(ConfigError::InvalidConfiguration(format!(
                "--{flag_prefix}backend, --{flag_prefix}model, and --{flag_prefix}effort must all be provided together"
            ))
            .into()),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestArtifact {
    pub name: String,
    pub instructions: String,
    pub input: Value,
    pub schema: Value,
}

impl RequestArtifact {
    pub fn from_request(request: &StructuredRequest) -> Result<(Self, Value)> {
        let input: Value = serde_json::from_str(&request.input.text())?;
        let artifact = Self {
            name: request.name.clone(),
            instructions: request.instructions.clone(),
            input: input.clone(),
            schema: request.schema.clone(),
        };
        Ok((artifact, input))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RecordedMetrics {
    pub duration_ms: u64,
    pub request_attempts: u32,
    pub retry_wait_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cli_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instructions_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_reused: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_strategy: Option<CacheStrategyKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prefix_cache_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compacted: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub physical_input_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_warning: Option<ContextWarning>,
}

impl From<&ModelMetrics> for RecordedMetrics {
    fn from(metrics: &ModelMetrics) -> Self {
        Self {
            duration_ms: metrics.duration_ms,
            request_attempts: metrics.request_attempts,
            retry_wait_ms: metrics.retry_wait_ms,
            cli_version: metrics.cli_version.clone(),
            instructions_bytes: metrics.instructions_bytes,
            session_reused: metrics.session_reused,
            cache_strategy: metrics.cache_strategy,
            prefix_cache_key: metrics.prefix_cache_key.clone(),
            compacted: metrics.compacted,
            physical_input_tokens: metrics.physical_input_tokens,
            context_window: metrics.context_window,
            context_warning: metrics.context_warning.as_deref().cloned(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordedScope {
    Selection,
    Direction,
    Expressions,
}

impl RecordedScope {
    pub fn label(self) -> &'static str {
        match self {
            Self::Selection => "selection",
            Self::Direction => "direction",
            Self::Expressions => "expressions",
        }
    }
}

impl From<Scope> for RecordedScope {
    fn from(scope: Scope) -> Self {
        match scope {
            Scope::Selection => Self::Selection,
            Scope::Direction => Self::Direction,
            Scope::Expressions => Self::Expressions,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RepairRecord {
    pub round: usize,
    pub scope: RecordedScope,
    pub error: String,
    pub rejected_output: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metrics: Option<RecordedMetrics>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RecordedOutput {
    pub value: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metrics: Option<RecordedMetrics>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repairs: Option<Vec<RepairRecord>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct JobRecord {
    pub turn: usize,
    pub id: Uuid,
    pub title: String,
    pub predicted: bool,
    pub image_url: String,
    pub prompt: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct TurnSummary {
    pub turn: usize,
    pub summary: String,
    pub track: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prediction_warning: Option<String>,
    pub jobs: Vec<JobRecord>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection_repairs: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direction_repairs: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection_usage: Option<Usage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direction_usage: Option<Usage>,
}

pub(super) fn read_recorded_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let raw = std::fs::read_to_string(path).map_err(|error| {
        ComponentError::InvalidModelOutput(format!(
            "failed to read recorded artifact {}: {error}",
            path.display()
        ))
    })?;
    serde_json::from_str(&raw).map_err(|error| {
        ComponentError::InvalidModelOutput(format!(
            "invalid JSON in recorded artifact {}: {error}",
            path.display()
        ))
        .into()
    })
}
