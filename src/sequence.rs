//! Proposed story structure is derived state, never canonical story history.
use std::{collections::HashSet, future::Future, pin::Pin};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{Error, Result, model_client::ModelOutput, runtime_types::ContextDraft};

pub trait SequenceDirectorClient: Send + Sync {
    fn model_name(&self) -> &str;
    fn backend_name(&self) -> &'static str;
    fn direct<'a>(
        &'a self,
        instructions: &'a str,
        input: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<ModelOutput<DirectorResult>>> + Send + 'a>>;
}

pub struct GeminiDirector {
    pub client: crate::model_client::GeminiWriterClient,
    pub thinking_enabled: bool,
}

impl SequenceDirectorClient for GeminiDirector {
    fn model_name(&self) -> &str {
        crate::model_client::WriterClient::model_name(&self.client)
    }
    fn backend_name(&self) -> &'static str {
        "gemini"
    }
    fn direct<'a>(
        &'a self,
        instructions: &'a str,
        input: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<ModelOutput<DirectorResult>>> + Send + 'a>> {
        Box::pin(async move {
            self.client
                .generate(instructions, &[], input, None, self.thinking_enabled, None)
                .await
        })
    }
}

impl SequenceDirectorClient for crate::model_client::OpenAiCorrectorClient {
    fn model_name(&self) -> &str {
        crate::model_client::CorrectorClient::model_name(self)
    }
    fn backend_name(&self) -> &'static str {
        crate::model_client::CorrectorClient::backend_name(self)
    }
    fn direct<'a>(
        &'a self,
        instructions: &'a str,
        input: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<ModelOutput<DirectorResult>>> + Send + 'a>> {
        Box::pin(async move {
            self.structured(
                instructions,
                "",
                "",
                "",
                "",
                input,
                "nekos-sequence-director-v1",
                "sequence_director",
            )
            .await
        })
    }
}

impl SequenceDirectorClient for crate::codex_app_server::CodexAppServerClient {
    fn model_name(&self) -> &str {
        crate::model_client::CorrectorClient::model_name(self)
    }
    fn backend_name(&self) -> &'static str {
        "codex-app-server"
    }
    fn direct<'a>(
        &'a self,
        instructions: &'a str,
        input: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<ModelOutput<DirectorResult>>> + Send + 'a>> {
        Box::pin(async move { self.direct_once(instructions, input).await })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    pub summary: String,
    pub source_turn_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Start,
    Continue,
    Adapt,
    Replace,
    Close,
    Hold,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CharacterDrive {
    pub character: String,
    pub desire: String,
    pub appraisal_hypothesis: String,
    pub prior_basis: String,
    pub reconsider_when: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ExperienceDesign {
    pub character_appeal: String,
    pub interaction_engine: String,
    pub aftertaste: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BeatStatus {
    Planned,
    Active,
    Completed,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Beat {
    pub id: String,
    pub status: BeatStatus,
    pub depends_on: Option<String>,
    pub entry_condition: String,
    pub character_move: String,
    pub expected_change: String,
    pub continuation_logic: String,
    pub exit_signals: String,
    pub adaptation_boundary: String,
    pub player_dependency: String,
    pub actual_result: Option<Evidence>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SequenceProposal {
    pub id: String,
    pub revision: u32,
    pub dramatic_function: Vec<String>,
    pub core_experience: String,
    pub character_drives: Vec<CharacterDrive>,
    pub experience_design: ExperienceDesign,
    pub beat_plan: Vec<Beat>,
    pub current_beat_id: String,
    pub possible_landings: Vec<String>,
    pub intended_emotional_curve: Vec<String>,
    pub abandon_when: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Ending {
    Completed,
    Abandoned,
    Interrupted,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SequenceRecord {
    pub id: String,
    pub ending: Ending,
    pub dramatic_function: Vec<String>,
    pub leading_characters: Vec<String>,
    pub interaction_patterns: Vec<String>,
    pub emotional_curve: Vec<String>,
    pub outcome: Evidence,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SetupStatus {
    Open,
    PaidOff,
    Invalidated,
    Abandoned,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Setup {
    pub id: String,
    pub established: Evidence,
    pub known_by: Vec<String>,
    pub status: SetupStatus,
    pub resolution: Option<Evidence>,
    pub possible_payoff: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Experience {
    pub id: String,
    pub character: String,
    pub event: Evidence,
    pub subjective_interpretation: String,
    pub unresolved_desire: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ObservedUpdate {
    pub progress: Option<Evidence>,
    pub made_progress: bool,
    pub ended_sequences: Vec<SequenceRecord>,
    pub setup_updates: Vec<Setup>,
    pub experience_updates: Vec<Experience>,
    pub refusal_updates: Vec<Evidence>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WriterBrief {
    pub local_change: String,
    pub acting_characters: Vec<String>,
    pub action_direction: String,
    pub available_opportunities: Vec<String>,
    pub player_boundary: String,
    pub stop_when: String,
    pub plant_now: Vec<String>,
    pub payoff_now: Vec<String>,
    pub defer: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DirectorResult {
    pub observed_update: ObservedUpdate,
    pub decision: Decision,
    pub reason: String,
    pub sequence_proposal: Option<SequenceProposal>,
    pub writer_brief: WriterBrief,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SequenceState {
    pub version: u32,
    pub observed_through_turn_id: Option<String>,
    pub context_fingerprint: String,
    pub active: Option<SequenceProposal>,
    pub active_started_after_turn_id: Option<String>,
    pub last_progress: Option<Evidence>,
    pub no_progress_turns: u32,
    pub recent_sequences: Vec<SequenceRecord>,
    pub setups: Vec<Setup>,
    pub experiences: Vec<Experience>,
    pub refusals: Vec<Evidence>,
}

impl Default for SequenceState {
    fn default() -> Self {
        Self {
            version: 2,
            observed_through_turn_id: None,
            context_fingerprint: String::new(),
            active: None,
            active_started_after_turn_id: None,
            last_progress: None,
            no_progress_turns: 0,
            recent_sequences: vec![],
            setups: vec![],
            experiences: vec![],
            refusals: vec![],
        }
    }
}

pub fn fingerprint(context: &ContextDraft, instructions: &str) -> String {
    let mut hash = Sha256::new();
    for part in [
        instructions,
        &context.character_canon,
        &context.scene_context,
        &context.session.player_character,
        &context.session.context_revision.to_string(),
    ] {
        hash.update(part.as_bytes());
        hash.update([0]);
    }
    format!("{:x}", hash.finalize())
}

fn invalid(message: &str) -> Error {
    Error::InvalidModelOutput(format!("director: {message}"))
}

impl DirectorResult {
    /// Only committed turn IDs can support observations; current input is still pending.
    #[allow(clippy::too_many_lines)]
    pub fn apply(
        &self,
        previous: &SequenceState,
        context: &ContextDraft,
        fingerprint: String,
    ) -> Result<SequenceState> {
        let ids: HashSet<&str> = context
            .transcript
            .iter()
            .map(|t| t.turn.id.as_str())
            .collect();
        let evidence = |e: &Evidence| -> Result<()> {
            if e.summary.trim().is_empty()
                || e.source_turn_ids.is_empty()
                || e.source_turn_ids
                    .iter()
                    .any(|id| !ids.contains(id.as_str()))
            {
                return Err(invalid(
                    "observations require nonempty evidence from this committed branch",
                ));
            }
            Ok(())
        };
        if self.reason.trim().is_empty()
            || self.writer_brief.local_change.trim().is_empty()
            || self.writer_brief.player_boundary.trim().is_empty()
        {
            return Err(invalid(
                "reason, local_change and player_boundary are required",
            ));
        }
        if self
            .writer_brief
            .acting_characters
            .iter()
            .any(|name| name.trim() == context.session.player_character.trim())
        {
            return Err(invalid(
                "writer brief cannot assign autonomous actions to the player character",
            ));
        }
        if previous.version != 2
            || previous
                .observed_through_turn_id
                .as_ref()
                .is_some_and(|id| !ids.contains(id.as_str()))
        {
            return Err(invalid("incompatible or cross-branch observation boundary"));
        }
        let update = &self.observed_update;
        if let Some(e) = &update.progress {
            evidence(e)?;
        }
        if update.made_progress && update.progress.is_none() {
            return Err(invalid("progress needs evidence"));
        }
        if update.made_progress {
            let boundary = previous
                .observed_through_turn_id
                .as_ref()
                .and_then(|id| context.transcript.iter().position(|t| &t.turn.id == id));
            let fresh = update
                .progress
                .as_ref()
                .unwrap()
                .source_turn_ids
                .iter()
                .any(|id| {
                    context
                        .transcript
                        .iter()
                        .position(|t| &t.turn.id == id)
                        .is_some_and(|index| boundary.is_none_or(|old| index > old))
                });
            if !fresh {
                return Err(invalid("new progress must cite a newly observed turn"));
            }
        }
        let old_id = previous.active.as_ref().map(|p| p.id.as_str());
        if update.ended_sequences.len() > 1 {
            return Err(invalid("only the active sequence may end"));
        }
        for record in &update.ended_sequences {
            if Some(record.id.as_str()) != old_id {
                return Err(invalid("ended sequence must be the active sequence"));
            }
            evidence(&record.outcome)?;
        }
        let new_id = self.sequence_proposal.as_ref().map(|p| p.id.as_str());
        let ending = !update.ended_sequences.is_empty();
        let valid_transition = match self.decision {
            Decision::Start => old_id.is_none() && new_id.is_some() && !ending,
            Decision::Continue | Decision::Adapt => old_id.is_some() && old_id == new_id && !ending,
            Decision::Replace => old_id.is_some() && new_id.is_some() && old_id != new_id && ending,
            Decision::Close => old_id.is_some() && new_id.is_none() && ending,
            Decision::Hold => old_id == new_id && !ending,
        };
        // Refusal in the current input can change a proposal immediately, but an ending
        // still cites the already enacted sequence, not an invented future payoff.
        if !valid_transition {
            return Err(invalid("inconsistent decision/proposal/ending"));
        }
        if let Some(p) = &self.sequence_proposal {
            if p.id.trim().is_empty()
                || p.core_experience.trim().is_empty()
                || p.character_drives.is_empty()
                || p.beat_plan.is_empty()
                || p.beat_plan.len() > 6
                || p.experience_design.character_appeal.trim().is_empty()
                || p.experience_design.interaction_engine.trim().is_empty()
                || p.experience_design.aftertaste.trim().is_empty()
                || p.possible_landings.is_empty()
            {
                return Err(invalid(
                    "proposal requires identity, experience design, character motivation, landing and one to six beats",
                ));
            }
            let mut seen = HashSet::new();
            let mut active_count = 0;
            for beat in &p.beat_plan {
                if beat.id.trim().is_empty()
                    || seen.contains(beat.id.as_str())
                    || beat
                        .depends_on
                        .as_ref()
                        .is_some_and(|id| !seen.contains(id.as_str()))
                    || [
                        &beat.entry_condition,
                        &beat.character_move,
                        &beat.expected_change,
                        &beat.continuation_logic,
                        &beat.exit_signals,
                        &beat.adaptation_boundary,
                        &beat.player_dependency,
                    ]
                    .iter()
                    .any(|s| s.trim().is_empty())
                {
                    return Err(invalid(
                        "beats require unique ids, earlier dependencies and nonempty causal fields",
                    ));
                }
                seen.insert(beat.id.as_str());
                match beat.status {
                    BeatStatus::Completed => {
                        evidence(beat.actual_result.as_ref().ok_or_else(|| {
                            invalid("completed beat requires committed evidence")
                        })?)?;
                    }
                    BeatStatus::Active | BeatStatus::Planned => {
                        if beat.actual_result.is_some() {
                            return Err(invalid("unfinished beat cannot claim an actual result"));
                        }
                    }
                }
                if beat.status == BeatStatus::Active {
                    active_count += 1;
                    if beat.id != p.current_beat_id {
                        return Err(invalid("active beat must match current_beat_id"));
                    }
                    if beat.depends_on.as_ref().is_some_and(|id| {
                        !p.beat_plan
                            .iter()
                            .any(|b| &b.id == id && b.status == BeatStatus::Completed)
                    }) {
                        return Err(invalid("active beat dependency must be completed"));
                    }
                }
            }
            if active_count != 1 {
                return Err(invalid("proposal requires exactly one active beat"));
            }
            let expected = if old_id == new_id {
                previous
                    .active
                    .as_ref()
                    .unwrap()
                    .revision
                    .checked_add(1)
                    .ok_or_else(|| invalid("revision overflow"))?
            } else {
                1
            };
            if p.revision != expected {
                return Err(invalid("proposal revision must increment, or start at one"));
            }
            if old_id != new_id && previous.recent_sequences.iter().any(|s| s.id == p.id) {
                return Err(invalid("cannot reuse ended sequence id"));
            }
        }
        let mut next = previous.clone();
        next.version = 2;
        next.context_fingerprint = fingerprint;
        next.observed_through_turn_id
            .clone_from(&context.session.last_turn_id);
        next.no_progress_turns = if update.made_progress || old_id != new_id {
            0
        } else if previous.observed_through_turn_id != context.session.last_turn_id
            && old_id.is_some()
        {
            previous.no_progress_turns.saturating_add(1)
        } else {
            previous.no_progress_turns
        };
        if old_id != new_id {
            next.active_started_after_turn_id
                .clone_from(&context.session.last_turn_id);
        }
        next.active.clone_from(&self.sequence_proposal);
        if update.progress.is_some() {
            next.last_progress.clone_from(&update.progress);
        }
        next.recent_sequences.extend(update.ended_sequences.clone());
        if next.recent_sequences.len() > 6 {
            next.recent_sequences
                .drain(..next.recent_sequences.len() - 6);
        }
        let mut updated_ids = HashSet::new();
        for setup in &update.setup_updates {
            if setup.id.trim().is_empty() || !updated_ids.insert(&setup.id) {
                return Err(invalid("duplicate or empty setup id"));
            }
            evidence(&setup.established)?;
            if let Some(e) = &setup.resolution {
                evidence(e)?;
            }
            if (setup.status == SetupStatus::Open) != setup.resolution.is_none() {
                return Err(invalid("closed setup requires resolution evidence"));
            }
            if let Some(old) = next.setups.iter_mut().find(|s| s.id == setup.id) {
                if old.established != setup.established {
                    return Err(invalid("cannot rewrite setup origin"));
                }
                *old = setup.clone();
            } else {
                next.setups.push(setup.clone());
            }
        }
        updated_ids.clear();
        for experience in &update.experience_updates {
            if experience.id.trim().is_empty() || !updated_ids.insert(&experience.id) {
                return Err(invalid("duplicate or empty experience id"));
            }
            evidence(&experience.event)?;
            if let Some(old) = next.experiences.iter_mut().find(|e| e.id == experience.id) {
                *old = experience.clone();
            } else {
                next.experiences.push(experience.clone());
            }
        }
        for refusal in &update.refusal_updates {
            evidence(refusal)?;
            if !next.refusals.contains(refusal) {
                next.refusals.push(refusal.clone());
            }
        }
        Ok(next)
    }
}

/// Include recent text plus original sources for all retained derived memories.
pub fn director_input(
    context: &ContextDraft,
    state: &SequenceState,
    input: &str,
    fingerprint: &str,
) -> Result<String> {
    let mut required = HashSet::new();
    let mut add = |e: &Evidence| {
        required.extend(e.source_turn_ids.iter().cloned());
    };
    if let Some(e) = &state.last_progress {
        add(e);
    }
    for s in &state.recent_sequences {
        add(&s.outcome);
    }
    for s in &state.setups {
        add(&s.established);
        if let Some(e) = &s.resolution {
            add(e);
        }
    }
    for e in &state.experiences {
        add(&e.event);
    }
    for e in &state.refusals {
        add(e);
    }
    let observed = state
        .observed_through_turn_id
        .as_ref()
        .and_then(|id| context.transcript.iter().position(|t| &t.turn.id == id));
    let active_start = state
        .active_started_after_turn_id
        .as_ref()
        .and_then(|id| context.transcript.iter().position(|t| &t.turn.id == id));
    let recent_start = context.transcript.len().saturating_sub(12);
    let turns: Vec<_> = context.transcript.iter().enumerate().filter(|(i, t)| {
        *i >= recent_start || required.contains(&t.turn.id) || observed.is_none_or(|n| *i > n)
            || (state.active.is_some() && active_start.is_none_or(|n| *i > n))
    }).map(|(_, t)| serde_json::json!({"turn_id":t.turn.id,"user_input":t.turn.user_input,"narrative":t.narrative,"end_time":t.turn.end_time})).collect();
    Ok(serde_json::to_string(&serde_json::json!({
        "player_character":context.session.player_character,"scene":context.scene_context,
        "session_canon":context.character_canon,"current_time":context.current_time,
        "current_input_not_yet_committed":input,"sequence_state":state,
        "configuration_changed":state.context_fingerprint != fingerprint,
        "suggested_new_sequence_id":uuid::Uuid::now_v7().to_string(),
        "committed_turns":turns
    }))?)
}

pub fn append_brief(input: &mut String, result: &DirectorResult) -> Result<()> {
    input.push_str("\n\n## Sequence Director 本轮简报（创作提案，不是已发生事实）\n");
    input.push_str(&serde_json::to_string(&serde_json::json!({
        "decision":result.decision,"reason":result.reason,
        "character_drives":result.sequence_proposal.as_ref().map(|s| &s.character_drives),
        "core_experience":result.sequence_proposal.as_ref().map(|s| &s.core_experience),
        "experience_design":result.sequence_proposal.as_ref().map(|s| &s.experience_design),
        "current_beat":result.sequence_proposal.as_ref().and_then(|s| s.beat_plan.iter().find(|b| b.id == s.current_beat_id)),
        "writer_brief":result.writer_brief
    }))?);
    Ok(())
}
