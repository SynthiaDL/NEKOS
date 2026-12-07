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
mod tests {
    use super::*;
    use crate::components::context::TranscriptTurn;
    use nekos_contracts::persistence::{ArchivedTurn, Session};
    fn config() -> RepetitionConfig {
        RepetitionConfig {
            enabled: true,
            actors: vec!["npc".into()],
            history: HistoryPolicy::compact(55_000, 16).unwrap(),
            instructions: "for {{PLAYER_CHARACTER}}".into(),
            finding_intro: include_str!("../../../prompts/review/repetition-finding-intro.md")
                .trim()
                .into(),
            revision_guidance: "## 重复修正的局部授权\n局部授权说明".into(),
            recent_window: 8,
            focus_window: 4,
            replay_window: 16,
        }
    }
    fn checked_config(repetition: RepetitionConfig) -> super::super::config::CheckedReviewConfig {
        let mut raw = super::super::config::file::ReviewConfigFile::parse(include_str!(
            "../../../review.toml"
        ))
        .unwrap()
        .resolve(std::path::Path::new("."))
        .unwrap()
        .into_unchecked();
        raw.repetition = repetition;
        raw.check().unwrap()
    }
    fn context() -> StoryContext {
        StoryContext {
            session: Session {
                id: "session".into(),
                player_character: "player".into(),
                scene_id: None,
                fork_origin: None,
                last_turn_id: Some("t20".into()),
                context_revision: 0,
            },
            current_time: "2026-11-05T00:00:00Z".into(),
            scene_context: "scene".into(),
            transcript: (1..=20)
                .map(|n| TranscriptTurn {
                    turn: ArchivedTurn {
                        id: format!("t{n}"),
                        session_id: "session".into(),
                        parent_turn_id: None,
                        request_id: format!("r{n}"),
                        turn_sequence: n,
                        user_input: format!("input-{n}"),
                        end_time: "2026-11-05T00:00:00Z".into(),
                    },
                    narrative: format!("narrative-{n}"),
                })
                .collect(),
        }
    }
    fn request(context: &StoryContext) -> RepetitionRequest {
        let checked = checked_config(config());
        prepare(
            checked.repetition(),
            &RepetitionInput {
                context,
                user_input: "current input",
                draft: &crate::components::writing::TurnDraft::new(
                    99,
                    "npc repeats the extra comment".into(),
                )
                .check("player")
                .unwrap(),
                planner_context: None,
                attempt_id: "attempt",
                request_id: "request",
            },
        )
        .unwrap()
    }
    fn result() -> RepetitionResult {
        RepetitionResult {
            feedback: vec![Feedback {
                fragment: "extra comment".into(),
                instruction: "concentrated writer-added commentary; omit the extra comment".into(),
                actors: vec!["npc".into()],
                evidence: vec![Evidence {
                    dimension: Dimension::Recent,
                    turns: vec![19, 20],
                }],
                planner_refs: vec![],
                preserve: vec![
                    "valid direction, player request and first choice consequence".into(),
                ],
                editable_scope: EditableScope::RewriteRealization,
            }],
        }
    }
    fn parse_metadata(raw: &str) -> Option<serde_json::Value> {
        let rest = raw.strip_prefix("## metadata\n")?;
        let line = rest.lines().next().unwrap();
        Some(serde_json::from_str(line).unwrap())
    }
    #[test]
    fn request_exposes_independent_windows_with_explicit_committed_identity() {
        let mut story = context();
        story.transcript[4].turn.user_input = "line 1\n\"quoted\" input-5".into();
        story.transcript[4].narrative = "npc: \"quoted\"\nline 2".into();
        let checked = checked_config(config());
        let request = prepare(
            checked.repetition(),
            &RepetitionInput {
                context: &story,
                user_input: "current \"input\"\nnext line",
                draft: &crate::components::writing::TurnDraft::new(
                    99,
                    "npc: \"repeats\"\nthe extra comment".into(),
                )
                .check("player")
                .unwrap(),
                planner_context: None,
                attempt_id: "attempt",
                request_id: "request",
            },
        )
        .unwrap();
        let raw_text = request.context.input.text();
        let metadata = parse_metadata(&raw_text).expect("metadata section");
        assert!(metadata.get("recent_history").is_none());
        assert!(metadata.get("replay_history").is_none());
        assert_eq!(metadata["recent_from_turn"], 13);
        assert_eq!(metadata["replay_from_turn"], 5);
        assert!(metadata.get("policy").is_none());
        assert!(metadata.get("actors").is_none());
        assert!(metadata.get("planner_context").is_none());
        assert!(!raw_text.contains("## history"));
        assert!(!raw_text.contains("narrative-5"));
        assert!(!raw_text.contains("narrative-20"));
        let (_, current_section) = raw_text.split_once("\n\n## current\n\n").unwrap();
        assert_eq!(
            current_section,
            "### turn: 21\n\n[user_input]\ncurrent \"input\"\nnext line\n\n[narrative]\nnpc: \"repeats\"\nthe extra comment"
        );
        assert!(!raw_text.contains("\\n"));
        assert!(!raw_text.contains("\\\""));
        assert!(!raw_text.contains("\"turn_id\""));
        assert!(!raw_text.contains("\"actors\""));
        assert!(!raw_text.contains("\"scene\""));
        assert!(!raw_text.contains("elapsed_minutes"));
        assert!(!raw_text.contains("\"options\""));
        assert_eq!(
            request.context.kind,
            nekos_inference::ContextKind::Snapshot {
                isolation: SnapshotIsolation::Strict
            }
        );
        assert_eq!(request.context.prefix_scope, PrefixScope::Private);
        assert_eq!(
            request.context.compaction,
            nekos_inference::CompactionPolicy::compact(55_000, 16).unwrap()
        );
        assert_eq!(
            request.context.required_from_entry_id.as_deref(),
            Some("t5")
        );
        assert!(!request.context.fixed.is_empty());
        assert_eq!(request.context.history.len(), 20);
        assert_eq!(request.context.history[4].id, "t5");
        let turn5_text = request.context.history[4].messages[0].parts[0]["text"]
            .as_str()
            .unwrap();
        assert!(turn5_text.contains("### Turn 5 | "));
        assert!(turn5_text.contains("line 1\n\"quoted\" input-5"));
        assert!(turn5_text.contains("npc: \"quoted\"\nline 2"));
        assert!(request.instructions.starts_with("for player\n\n## 本任务固定配置"));
        assert!(request.instructions.contains("- `recent_window`: 8"));
        assert!(request.instructions.contains("- `focus_window`: 4"));
        assert!(request.instructions.contains("- `replay_window`: 16"));
        assert!(request.instructions.contains("- `actors`: [\"npc\"]"));
        assert_eq!(
            request.context.authority.unwrap().committed_turn_ids,
            (1..=20).map(|n| format!("t{n}")).collect::<Vec<_>>()
        );
    }
    #[test]
    fn merged_evidence_keeps_independent_windows() {
        let request = request(&context());
        let mut older = result();
        older.feedback[0].evidence[0].turns = vec![5];
        assert!(request.accept(older.clone()).is_err());
        older.feedback[0].evidence[0].dimension = Dimension::Replay;
        assert!(request.accept(older.clone()).is_ok());
        // Turns earlier than replay_from_turn remain in physical history for prefix continuity
        // but must still be rejected as replay evidence.
        let mut before_replay_window = older.clone();
        before_replay_window.feedback[0].evidence[0].turns = vec![4];
        assert!(request.accept(before_replay_window).is_err());
        older.feedback[0].evidence.push(Evidence {
            dimension: Dimension::Recent,
            turns: vec![5],
        });
        assert!(request.accept(older.clone()).is_err());
        older.feedback[0].evidence[1].turns = vec![19];
        assert!(request.accept(older.clone()).is_ok());
        older.feedback[0].evidence[0].turns = vec![21];
        assert!(request.accept(older).is_err());
    }
    #[test]
    fn final_feedback_needs_no_redundant_judgment_or_pattern() {
        let wire = serde_json::to_value(result()).unwrap();
        assert_eq!(wire.as_object().unwrap().len(), 1);
        let parsed: RepetitionResult = serde_json::from_value(wire.clone()).unwrap();
        assert!(
            request(&context())
                .accept(parsed)
                .unwrap()
                .requires_revision()
        );
        let schema = serde_json::to_value(schema_for!(RepetitionResult)).unwrap();
        assert!(schema["properties"].get("recent").is_none());
        assert!(schema["properties"].get("replay").is_none());
        let mut obsolete = wire;
        obsolete["recent"] = serde_json::json!([]);
        assert!(serde_json::from_value::<RepetitionResult>(obsolete).is_err());
    }
    #[test]
    fn final_feedback_rejects_missing_content_unknown_actors_and_duplicates() {
        let request = request(&context());
        for field in ["fragment", "instruction", "preserve", "actors", "evidence"] {
            let mut value = serde_json::to_value(result()).unwrap();
            value["feedback"][0][field] = if matches!(field, "fragment" | "instruction") {
                serde_json::json!("")
            } else {
                serde_json::json!([])
            };
            assert!(
                request
                    .accept(serde_json::from_value(value).unwrap())
                    .is_err(),
                "{field}"
            );
        }
        let mut unknown = result();
        unknown.feedback[0].actors = vec!["unknown".into()];
        assert!(request.accept(unknown).is_err());
        let mut duplicate = result();
        duplicate.feedback.push(duplicate.feedback[0].clone());
        assert!(request.accept(duplicate).is_err());
        let mut duplicate = result();
        let group = duplicate.feedback[0].evidence[0].clone();
        duplicate.feedback[0].evidence.push(group);
        assert!(request.accept(duplicate).is_err());
    }
    #[test]
    fn feedback_must_locate_current_text_not_paraphrase_or_history() {
        let request = request(&context());
        let mut unrelated = result();
        unrelated.feedback[0].fragment = "a paraphrase of the comment".into();
        assert!(request.accept(unrelated).is_err());
        let mut wider = result();
        wider.feedback[0].fragment = "npc repeats the extra comment".into();
        assert!(request.accept(wider).is_ok());
    }
    #[test]
    fn edit_scope_cannot_erase_committed_facts_or_invent_pending_openings() {
        let request = request(&context());
        let mut committed = result();
        committed.feedback[0].editable_scope = EditableScope::ContinueCommittedEventOnly;
        assert!(request.accept(committed).is_ok());
        let mut pending = result();
        pending.feedback[0].editable_scope = EditableScope::ReviseUncommittedOpening;
        assert!(request.accept(pending.clone()).is_err());
        pending.feedback[0].planner_refs = vec!["invented-opening".into()];
        assert!(request.accept(pending).is_err());
    }
    #[test]
    fn empty_history_allows_clear_verdict_without_fabricated_evidence() {
        let mut context = context();
        context.transcript.clear();
        context.session.last_turn_id = None;
        let request = request(&context);
        let raw_text = request.context.input.text();
        assert!(parse_metadata(&raw_text).is_none());
        assert!(raw_text.starts_with("## current\n\n### turn: 1\n\n"));
        assert_eq!(request.context.required_from_entry_id, None);
        assert!(request.context.history.is_empty());
        let mut clear = result();
        clear.feedback.clear();
        assert!(!request.accept(clear).unwrap().requires_revision());
        assert!(
            request
                .context
                .authority
                .unwrap()
                .committed_turn_ids
                .is_empty()
        );
    }
    #[test]
    fn opening_edit_authority_uses_typed_pending_proposals_not_reference_spelling() {
        use crate::components::planning::{
            drama::events::{ComedyBeatMode, ComedyOpening, HookCandidate},
            proposals::{Proposal, ProposalContent},
        };
        let context = context();
        let proposals = [
            Proposal {
                reference: "renamed-current-proposal".into(),
                content: ProposalContent::Opening {
                    direction_id: "d".into(),
                    opening: ComedyOpening {
                        mode: ComedyBeatMode::Closing,
                        buildup: "extra comment".into(),
                        punch: "line".into(),
                        aftershock: Some("after".into()),
                        new_details: vec![],
                        actors: vec!["npc".into()],
                        selection_actors: vec!["npc".into()],
                        unresolved: "response".into(),
                        gag_premise: None,
                    },
                },
            },
            Proposal {
                reference: "opening:misleading-label".into(),
                content: ProposalContent::Setup {
                    hook_id: "h".into(),
                    candidate: HookCandidate {
                        detail: "detail".into(),
                        existing_evidence: None,
                        earliest_time: None,
                    },
                },
            },
        ];
        let checked = checked_config(config());
        let request = prepare(
            checked.repetition(),
            &RepetitionInput {
                context: &context,
                user_input: "current input",
                draft: &crate::components::writing::TurnDraft::new(
                    99,
                    "npc repeats the extra comment".into(),
                )
                .check("player")
                .unwrap(),
                planner_context: Some(RepetitionView {
                    writing: None,
                    proposals: proposals.iter().map(Proposal::reference_view).collect(),
                    active_running_gag: None,
                }),
                attempt_id: "attempt",
                request_id: "request",
            },
        )
        .unwrap();
        let mut pending = result();
        pending.feedback[0].editable_scope = EditableScope::ReviseUncommittedOpening;
        pending.feedback[0].planner_refs = vec!["opening:misleading-label".into()];
        assert!(request.accept(pending.clone()).is_err());
        pending.feedback[0].planner_refs = vec!["renamed-current-proposal".into()];
        assert!(request.accept(pending).is_ok());
        assert_eq!(proposals[0].reference, "renamed-current-proposal");
        let raw_text = request.context.input.text();
        let metadata = parse_metadata(&raw_text).expect("metadata with planner_context");
        assert!(metadata.get("planner_context").is_some());
        assert_eq!(metadata["recent_from_turn"], 13);
        assert_eq!(metadata["replay_from_turn"], 5);

        let mut empty_story = context;
        empty_story.transcript.clear();
        empty_story.session.last_turn_id = None;
        let empty_with_planner = prepare(
            checked.repetition(),
            &RepetitionInput {
                context: &empty_story,
                user_input: "current input",
                draft: &crate::components::writing::TurnDraft::new(
                    99,
                    "npc repeats the extra comment".into(),
                )
                .check("player")
                .unwrap(),
                planner_context: Some(RepetitionView {
                    writing: None,
                    proposals: proposals.iter().map(Proposal::reference_view).collect(),
                    active_running_gag: None,
                }),
                attempt_id: "attempt",
                request_id: "request",
            },
        )
        .unwrap();
        let empty_raw = empty_with_planner.context.input.text();
        let empty_meta = parse_metadata(&empty_raw).expect("metadata when planner_context is set");
        assert!(empty_meta.get("planner_context").is_some());
        assert!(empty_meta.get("recent_from_turn").is_none());
        assert!(empty_meta.get("replay_from_turn").is_none());
        assert!(empty_raw.contains("\n\n## current\n\n"));
        assert!(!empty_raw.contains("## history"));
        assert_eq!(empty_with_planner.context.required_from_entry_id, None);
    }
    #[test]
    fn feedback_authorizes_adjustment_without_enforcing_aesthetic_goal_in_verification() {
        let cfg = config();
        let prompts = super::super::config::file::ReviewConfigFile::parse(include_str!(
            "../../../review.toml"
        ))
        .unwrap()
        .resolve(std::path::Path::new("."))
        .unwrap()
        .prompts
        .clone();
        let assessment = request(&context()).accept(result()).unwrap();
        let finding = assessment.finding(&cfg.finding_intro, "## 重复修正的局部授权\n局部授权细则");
        assert_eq!(
            finding.scope,
            super::super::requirements::RequirementScope::AuthorizedAdjustment
        );
        let requirements =
            super::super::requirements::RepairRequirements::new(vec![finding], vec![], &[])
                .unwrap();
        let verification = requirements.verification(&prompts);
        let (required, authorized) = verification.split_once("## 已授权的软调整").unwrap();
        assert!(!required.contains("extra comment"));
        assert!(authorized.contains("extra comment"));
        assert!(authorized.contains("软约束残留不判失败"));
        assert!(!verification.contains("## 重复修正的局部授权"));
        let repair = requirements.repair(&prompts);
        assert!(repair.contains("若去重必须取消有效方向，保留方向"));
        assert!(repair.contains("## 重复修正的局部授权"));
        assert!(repair.contains("局部授权细则"));

        let clear = request(&context())
            .accept(RepetitionResult { feedback: vec![] })
            .unwrap();
        assert!(
            clear
                .finding(&cfg.finding_intro, "## 重复修正的局部授权")
                .repair_guidance
                .is_none()
        );
    }
    #[test]
    fn runtime_player_character_is_excluded_from_repetition_actors() {
        let mut cfg = config();
        cfg.actors = vec!["npc".into(), "player".into()];
        let checked = checked_config(cfg);

        let context = context();
        let request = prepare(
            checked.repetition(),
            &RepetitionInput {
                context: &context,
                user_input: "current input",
                draft: &crate::components::writing::TurnDraft::new(
                    99,
                    "player and npc repeat the extra comment".into(),
                )
                .check("player")
                .unwrap(),
                planner_context: None,
                attempt_id: "attempt",
                request_id: "request",
            },
        )
        .unwrap();
        let raw_text = request.context.input.text();
        let metadata = parse_metadata(&raw_text).expect("metadata section");
        assert!(metadata.get("actors").is_none());
        assert!(!raw_text.contains("\"actors\""));
        assert!(request.instructions.contains("- `actors`: [\"npc\"]"));
        assert!(!request.instructions.contains("\"player\""));

        let mut targeting_player = result();
        targeting_player.feedback[0].actors = vec!["player".into()];
        assert!(request.accept(targeting_player).is_err());
    }
}
