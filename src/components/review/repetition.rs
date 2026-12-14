//! One post-draft repetition assessment. Evidence and edit authority stay typed until rendering.
use super::config::CheckedRepetitionConfig;
use crate::{
    Result,
    components::{
        context::{HistoryPolicy, PrefixScope, SnapshotIsolation, StoryContext, TurnContext},
        error::Error as ComponentError,
        planning::RepetitionView,
        prompt::render_player_character,
        writing::CheckedTurnDraft,
    },
};
use nekos_inference::{
    LogicalContext,
    types::{
        CallInput, CallOptions, ModelOutput, StructuredClient, StructuredRequest, execute_typed,
    },
};
use schemars::{JsonSchema, schema_for};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, fmt::Write as _};

#[derive(Debug, Clone)]
pub struct RepetitionConfig {
    pub enabled: bool,
    pub actors: Vec<String>,
    pub history: HistoryPolicy,
    pub instructions: String,
    pub finding_intro: String,
    pub revision_guidance: String,
    pub recent_window: usize,
    pub focus_window: usize,
    pub replay_window: usize,
}
impl RepetitionConfig {
    pub(crate) fn validate(&self) -> crate::config::Result<()> {
        if self.enabled {
            if !crate::components::has_unique_trimmed_names(&self.actors) {
                return Err(crate::config::Error::InvalidConfiguration(
                    "repetition.actors requires unique, nonempty NPC names".into(),
                ));
            }
            if self.instructions.trim().is_empty() {
                return Err(crate::config::Error::InvalidConfiguration(
                    "repetition requires independent instructions".into(),
                ));
            }
            if self.finding_intro.trim().is_empty() {
                return Err(crate::config::Error::InvalidConfiguration(
                    "repetition requires nonempty finding_intro".into(),
                ));
            }
            if self.revision_guidance.trim().is_empty() {
                return Err(crate::config::Error::InvalidConfiguration(
                    "repetition requires nonempty revision_guidance".into(),
                ));
            }
        }
        if self.focus_window == 0
            || self.focus_window > self.recent_window
            || self.recent_window > self.replay_window
            || self.replay_window > 1000
        {
            return Err(crate::config::Error::InvalidConfiguration(
                "repetition windows must satisfy 1 <= focus_window <= recent_window <= replay_window <= 1000"
                    .into(),
            ));
        }
        self.history
            .check_against_logical_window(self.replay_window, "repetition.replay_window")
            .map_err(crate::config::Error::InvalidConfiguration)?;
        Ok(())
    }
    pub(crate) fn is_active_for(&self, player_character: &str) -> bool {
        let player = player_character.trim();
        self.enabled && self.actors.iter().any(|actor| actor.as_str() != player)
    }
}

pub struct RepetitionInput<'a> {
    pub context: &'a StoryContext,
    pub user_input: &'a str,
    pub draft: &'a CheckedTurnDraft,
    pub planner_context: Option<RepetitionView<'a>>,
    pub attempt_id: &'a str,
    pub request_id: &'a str,
}
/// Prepared request keeps the evidence boundaries needed to accept its response.
pub struct RepetitionRequest {
    pub instructions: String,
    pub context: LogicalContext,
    actors: BTreeSet<String>,
    recent_turns: BTreeSet<u64>,
    replay_turns: BTreeSet<u64>,
    planner_refs: BTreeSet<String>,
    pending_opening_refs: BTreeSet<String>,
    narrative: String,
}

fn render_instructions(
    config: CheckedRepetitionConfig<'_>,
    player_character: &str,
) -> Result<(Vec<String>, String)> {
    let player = player_character.trim();
    let actors: Vec<String> = config
        .actors
        .iter()
        .filter(|actor| actor.as_str() != player)
        .cloned()
        .collect();
    let mut instructions = render_player_character(&config.instructions, player_character);
    while instructions.ends_with('\n') {
        instructions.pop();
    }
    let actors_json = serde_json::to_string(&actors)?;
    let _ = write!(
        instructions,
        "\n\n## 本任务固定配置\n\n- `recent_window`: {}\n- `focus_window`: {}\n- `replay_window`: {}\n- `actors`: {actors_json}",
        config.recent_window, config.focus_window, config.replay_window,
    );
    Ok((actors, instructions))
}

/// Build the idle prewarm target for `repetition`'s private strict prefix base, sharing the exact
/// instructions, schema, compaction policy, and `required_from_entry_id` used by `prepare()`.
pub(crate) fn prewarm_target(
    config: CheckedRepetitionConfig<'_>,
    context: &StoryContext,
    request_id: &str,
) -> Result<Option<(StructuredRequest, LogicalContext)>> {
    if !config.is_active_for(&context.session.player_character) {
        return Ok(None);
    }
    let (_, instructions) = render_instructions(config, &context.session.player_character)?;
    let replay = crate::components::context::recent_slice(&context.transcript, config.replay_window);
    let replay_from_entry_id = replay.first().map(|t| t.turn.id.clone());
    let turn = TurnContext::new(context, "", request_id, request_id);
    let logical = turn.snapshot_with_prefix_scope(
        "repetition",
        config.history,
        PrefixScope::Private,
        SnapshotIsolation::Strict,
        replay_from_entry_id,
        CallInput::Text(String::new()),
    );
    let request = StructuredRequest {
        logical_context: Some(logical.clone()),
        name: "repetition".into(),
        instructions,
        input: CallInput::Text(String::new()),
        schema: repetition_schema()?,
        options: CallOptions::default(),
    };
    Ok(Some((request, logical)))
}

pub fn prepare(
    config: CheckedRepetitionConfig<'_>,
    input: &RepetitionInput<'_>,
) -> Result<RepetitionRequest> {
    #[derive(Serialize)]
    struct Metadata<'a> {
        #[serde(skip_serializing_if = "Option::is_none")]
        planner_context: Option<&'a RepetitionView<'a>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        recent_from_turn: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        replay_from_turn: Option<u64>,
    }
    let (actors, instructions) =
        render_instructions(config, &input.context.session.player_character)?;
    let history = &input.context.transcript;
    let recent = crate::components::context::recent_slice(history, config.recent_window);
    let replay = crate::components::context::recent_slice(history, config.replay_window);
    let planner_refs = input
        .planner_context
        .as_ref()
        .map_or_else(BTreeSet::new, |v| {
            v.references().into_iter().map(str::to_owned).collect()
        });
    let pending_opening_refs = input
        .planner_context
        .as_ref()
        .map_or_else(BTreeSet::new, |v| {
            v.pending_opening_references()
                .into_iter()
                .map(str::to_owned)
                .collect()
        });
    let recent_from_turn = recent.first().map(|t| t.turn.turn_sequence);
    let replay_from_turn = replay.first().map(|t| t.turn.turn_sequence);
    let replay_from_entry_id = replay.first().map(|t| t.turn.id.clone());
    let mut sections = Vec::with_capacity(2);
    if input.planner_context.is_some()
        || recent_from_turn.is_some()
        || replay_from_turn.is_some()
    {
        let metadata = Metadata {
            planner_context: input.planner_context.as_ref(),
            recent_from_turn,
            replay_from_turn,
        };
        sections.push(format!("## metadata\n{}", serde_json::to_string(&metadata)?));
    }
    sections.push(format!(
        "## current\n\n### turn: {}\n\n[user_input]\n{}\n\n[narrative]\n{}",
        input.context.next_turn_sequence(),
        input.user_input,
        input.draft.narrative,
    ));
    let turn = TurnContext::new(
        input.context,
        input.user_input,
        input.request_id,
        input.attempt_id,
    );
    let context = turn.snapshot_with_prefix_scope(
        "repetition",
        config.history,
        PrefixScope::Private,
        SnapshotIsolation::Strict,
        replay_from_entry_id,
        CallInput::Text(sections.join("\n\n")),
    );
    Ok(RepetitionRequest {
        instructions,
        context,
        actors: actors.into_iter().collect(),
        recent_turns: recent.iter().map(|t| t.turn.turn_sequence).collect(),
        replay_turns: replay.iter().map(|t| t.turn.turn_sequence).collect(),
        planner_refs,
        pending_opening_refs,
        narrative: input.draft.narrative.clone(),
    })
}

// Raw repetition wire DTOs stay private to this boundary module and omit `///`
// doc comments so internal notes never leak into the model-facing JSON Schema.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
enum Dimension {
    Recent,
    Replay,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum EditableScope {
    RewriteRealization,
    ReviseUncommittedOpening,
    ContinueCommittedEventOnly,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Feedback {
    #[schemars(length(min = 1))]
    fragment: String,
    #[schemars(length(min = 1))]
    instruction: String,
    #[schemars(length(min = 1))]
    actors: Vec<String>,
    #[schemars(length(min = 1))]
    evidence: Vec<Evidence>,
    planner_refs: Vec<String>,
    #[schemars(length(min = 1))]
    preserve: Vec<String>,
    editable_scope: EditableScope,
}
// Each evidence group belongs to its own configured window, even in merged feedback.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Evidence {
    dimension: Dimension,
    #[schemars(length(min = 1))]
    turns: Vec<u64>,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct RepetitionResult {
    feedback: Vec<Feedback>,
}

/// Build the repetition wire JSON schema without exporting raw wire DTOs.
pub fn repetition_schema() -> Result<serde_json::Value> {
    Ok(serde_json::to_value(schema_for!(RepetitionResult))?)
}

/// Only request-bound, validated feedback may authorize a revision.
///
/// ```compile_fail
/// use nekos::components::review::repetition::RepetitionAssessment;
/// fn deserialize_checked(raw: &str) -> RepetitionAssessment {
///     serde_json::from_str(raw).unwrap()
/// }
/// ```
///
/// ```compile_fail
/// use nekos::components::review::repetition::RepetitionResult;
/// let _: RepetitionResult = unimplemented!();
/// ```
#[derive(Debug, Clone, Serialize)]
pub struct RepetitionAssessment {
    result: RepetitionResult,
}
impl RepetitionAssessment {
    pub fn feedback_count(&self) -> usize {
        self.result.feedback.len()
    }
    pub fn requires_revision(&self) -> bool {
        !self.result.feedback.is_empty()
    }
    pub(crate) fn finding(
        &self,
        finding_intro: &str,
        revision_guidance: &str,
    ) -> super::requirements::Finding {
        let mut review = format!("{}\n", finding_intro.trim());
        for feedback in &self.result.feedback {
            let _ = write!(
                review,
                "\n{}\n",
                serde_json::to_string(feedback).expect("feedback is serializable")
            );
        }
        let guidance = (self.requires_revision() && !revision_guidance.trim().is_empty())
            .then(|| revision_guidance.trim().to_owned());
        super::requirements::Finding::adjustment("repetition", self.requires_revision(), review)
            .with_repair_guidance(guidance)
    }
}

pub async fn assess(
    client: &(impl StructuredClient + ?Sized),
    request: &RepetitionRequest,
) -> Result<ModelOutput<RepetitionAssessment>> {
    let task = StructuredRequest {
        logical_context: Some(request.context.clone()),
        name: "repetition".into(),
        instructions: request.instructions.clone(),
        input: request.context.input.clone(),
        schema: repetition_schema()?,
        options: CallOptions::default(),
    };
    execute_typed::<RepetitionResult>(client, task)
        .await?
        .into_completion()
        .try_map(|result| request.accept(result))
}
fn invalid(message: impl Into<String>) -> anyhow::Error {
    ComponentError::InvalidModelOutput(format!("repetition: {}", message.into())).into()
}
impl RepetitionRequest {
    /// Decode a raw repetition payload through the wire boundary and validate it against this request.
    pub fn decode_and_accept(&self, value: serde_json::Value) -> Result<RepetitionAssessment> {
        let result: RepetitionResult =
            serde_json::from_value(value).map_err(|error| invalid(error.to_string()))?;
        self.accept(result)
    }
    fn accept(&self, result: RepetitionResult) -> Result<RepetitionAssessment> {
        let mut fragments = BTreeSet::new();
        for feedback in &result.feedback {
            if !fragments.insert(&feedback.fragment) {
                return Err(invalid("feedback must consolidate duplicate fragments"));
            }
            self.check_feedback(feedback)?;
        }
        Ok(RepetitionAssessment { result })
    }
    fn check_feedback(&self, feedback: &Feedback) -> Result<()> {
        if feedback.fragment.trim().is_empty() || !self.narrative.contains(&feedback.fragment) {
            return Err(invalid(
                "feedback.fragment must be a nonempty exact current narrative excerpt",
            ));
        }
        if feedback.instruction.trim().is_empty() {
            return Err(invalid(
                "feedback.instruction must explain the repetition and requested adjustment",
            ));
        }
        if feedback.preserve.is_empty() || feedback.preserve.iter().any(|s| s.trim().is_empty()) {
            return Err(invalid(
                "feedback.preserve requires explicit preservation constraints",
            ));
        }
        if feedback.actors.is_empty()
            || !crate::components::has_unique_elements(&feedback.actors)
            || feedback
                .actors
                .iter()
                .any(|actor| !self.actors.contains(actor))
        {
            return Err(invalid("feedback.actors must name unique configured NPCs"));
        }
        self.check_evidence(&feedback.evidence)?;
        if !crate::components::has_unique_elements(&feedback.planner_refs)
            || feedback
                .planner_refs
                .iter()
                .any(|r| !self.planner_refs.contains(r))
        {
            return Err(invalid(
                "feedback.planner_refs contains duplicate or unknown references",
            ));
        }
        if feedback.editable_scope == EditableScope::ReviseUncommittedOpening
            && !feedback
                .planner_refs
                .iter()
                .any(|r| self.pending_opening_refs.contains(r))
        {
            return Err(invalid(
                "opening feedback requires a currently pending opening reference",
            ));
        }
        Ok(())
    }
    fn check_evidence(&self, evidence: &[Evidence]) -> Result<()> {
        if evidence.is_empty() {
            return Err(invalid("feedback.evidence requires committed evidence"));
        }
        let mut dimensions = BTreeSet::new();
        for group in evidence {
            if !dimensions.insert(group.dimension) {
                return Err(invalid("feedback.evidence must consolidate each dimension"));
            }
            let window = match group.dimension {
                Dimension::Recent => &self.recent_turns,
                Dimension::Replay => &self.replay_turns,
            };
            if group.turns.is_empty()
                || !crate::components::has_unique_elements(&group.turns)
                || group.turns.iter().any(|turn| !window.contains(turn))
            {
                return Err(invalid(format!(
                    "feedback.evidence {:?} requires unique committed turns inside its own window",
                    group.dimension
                )));
            }
        }
        Ok(())
    }
}

pub(crate) struct RepetitionCheck {
    request: RepetitionRequest,
}
impl RepetitionCheck {
    pub(crate) fn prepare(
        config: CheckedRepetitionConfig<'_>,
        turn: &TurnContext<'_>,
        world_context: &super::feedback::ReviewWorldContext,
        draft: &CheckedTurnDraft,
    ) -> Result<Option<Self>> {
        if !config.is_active_for(&turn.context.session.player_character) {
            return Ok(None);
        }
        let request = prepare(
            config,
            &RepetitionInput {
                context: turn.context,
                user_input: turn.input,
                draft,
                planner_context: world_context.repetition_view(),
                attempt_id: turn.attempt_id,
                request_id: turn.request_id,
            },
        )?;
        Ok(Some(Self { request }))
    }
    pub(crate) async fn assess(
        &self,
        client: &dyn StructuredClient,
    ) -> Result<ModelOutput<RepetitionAssessment>> {
        assess(client, &self.request).await
    }
}

#[cfg(test)]
#[path = "repetition_tests.rs"]
mod tests;
