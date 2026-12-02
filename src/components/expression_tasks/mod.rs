//! Configured expression classification, source-bound caching and turn-based decisions.
pub mod client;
pub mod config;
pub mod persistence;
pub mod policy;
use crate::{
    Result,
    components::{context::TurnContext, error::Error},
};
use config::{TaskChecked, TaskConfig, WorldMode};
use nekos_inference::{
    ContextKind, InputBinding, LogicalContext, PrefixScope, SnapshotIsolation,
    types::{CallInput, ModelContent, configuration_fingerprint},
};
use nekos_storage::Storage;
use persistence::CacheEntry;
use policy::{Label, Recognition};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RequestTarget {
    Candidate,
    Historical {
        turn_id: String,
        history_index: usize,
    },
}

pub struct Request {
    pub context: LogicalContext,
    pub instructions: String,
    pub source: String,
    pub target: RequestTarget,
    expected: BTreeMap<String, BTreeSet<String>>,
    speech: BTreeMap<String, String>,
}
impl Request {
    pub fn labels(&self, result: Recognition) -> Result<Vec<Label>> {
        let invalid = || {
            Error::InvalidModelOutput("expression task: require exact rule/actor/turn coverage and verbatim speech evidence".into())
        };
        let mut seen_rules = BTreeSet::new();
        let mut seen_pairs = BTreeSet::new();
        let mut labels = vec![];
        for r in result.rules {
            if !self.expected.contains_key(&r.rule_id) || !seen_rules.insert(r.rule_id.clone()) {
                return Err(invalid().into());
            }
            for d in r.results {
                if d.turn != "current"
                    || !self.expected[&r.rule_id].contains(&d.actor)
                    || !seen_pairs.insert((r.rule_id.clone(), d.actor.clone()))
                    || (d.present
                        && (d.evidence.trim().is_empty()
                            || !self.speech[&d.actor].contains(&d.evidence)))
                    || (!d.present && !d.evidence.is_empty())
                {
                    return Err(invalid().into());
                }
                labels.push(Label {
                    rule_id: r.rule_id.clone(),
                    actor: d.actor,
                    present: d.present,
                    evidence: d.evidence,
                });
            }
        }
        for (rule, actors) in &self.expected {
            if !seen_rules.contains(rule)
                || actors
                    .iter()
                    .any(|a| !seen_pairs.contains(&(rule.clone(), a.clone())))
            {
                return Err(invalid().into());
            }
        }
        Ok(labels)
    }
    pub fn is_empty(&self) -> bool {
        self.expected.is_empty()
    }
}
pub struct Prepared {
    namespace: String,
    cacheable: bool,
    history: Vec<Vec<Label>>,
    requests: Vec<Request>,
    candidate: Vec<Label>,
    candidate_cache: Option<CandidateCache>,
    narrative: String,
}
#[derive(Debug, Clone)]
pub struct CandidateCache {
    pub namespace: String,
    pub narrative: String,
    pub entry: CacheEntry,
}
impl CandidateCache {
    pub fn matches(&self, narrative: &str) -> bool {
        self.narrative == narrative
    }
}
#[derive(serde::Serialize)]
struct RuleDefinition<'a> {
    id: &'a str,
    actors: Vec<&'a str>,
    definition: String,
}

fn render_task_instructions(
    task: &TaskConfig<TaskChecked>,
    player_character: &str,
) -> Result<(bool, String)> {
    let canonical_player = task
        .ruleset
        .canonical(player_character.trim())
        .unwrap_or_else(|| player_character.trim());
    let definitions: Vec<_> = task
        .ruleset
        .rules
        .iter()
        .filter(|r| r.enabled)
        .filter_map(|r| {
            let actors: Vec<&str> = r
                .actors
                .iter()
                .map(String::as_str)
                .filter(|actor| *actor != canonical_player)
                .collect();
            (!actors.is_empty()).then(|| RuleDefinition {
                id: &r.id,
                actors,
                definition: crate::components::prompt::render_player_character(
                    &r.definition,
                    player_character,
                ),
            })
        })
        .collect();
    let has_rules = !definitions.is_empty();
    let mut instructions =
        crate::components::prompt::render_player_character(&task.instructions, player_character);
    while instructions.ends_with('\n') {
        instructions.pop();
    }
    let rules_json = serde_json::to_string(&definitions)?;
    instructions.push_str("\n\n## 启用的分类规则定义\n\n");
    instructions.push_str(&rules_json);
    Ok((has_rules, instructions))
}

fn fixed_messages(scene: Option<&str>, include_history: bool) -> Vec<ModelContent> {
    match (scene, include_history) {
        (Some(scene), true) => vec![ModelContent::user_text(format!(
            "## scene\n\n{scene}\n\n## history\n"
        ))],
        (Some(scene), false) => vec![ModelContent::user_text(format!("## scene\n\n{scene}"))],
        (None, true) => vec![ModelContent::user_text("## history\n")],
        (None, false) => vec![],
    }
}

/// Build the idle prewarm target for an expression task's `RequestTarget::Candidate` lane,
/// sharing the exact static instructions, schema, fixed projection (`scene` flag), and
/// `compaction` / `required_from_entry_id` used by live candidate recognition.
pub(crate) fn prewarm_target(
    task: &TaskConfig<TaskChecked>,
    context: &crate::components::context::StoryContext,
    request_id: &str,
) -> Result<Option<(nekos_inference::types::StructuredRequest, LogicalContext)>> {
    if !task.enabled || task.context.recent_turns == 0 {
        return Ok(None);
    }
    let (has_rules, instructions) =
        render_task_instructions(task, &context.session.player_character)?;
    if !has_rules {
        return Ok(None);
    }
    let lane = format!("expression_task:{}:current", task.id);
    let scene = task
        .context
        .scene
        .then_some(context.scene_context.as_str());
    let fixed = fixed_messages(scene, true);
    let history_entries: Vec<_> = context
        .transcript
        .iter()
        .map(crate::components::context::render_history_entry)
        .collect();
    let recent =
        crate::components::context::recent_slice(&context.transcript, task.context.recent_turns);
    let required_from_entry_id = recent.first().map(|t| t.turn.id.clone());
    let ids = context
        .transcript
        .iter()
        .map(|t| t.turn.id.clone())
        .collect();
    let authority = crate::components::context::authority_for_turn_ids(
        context,
        request_id,
        request_id,
        &lane,
        ids,
    );
    let logical = LogicalContext {
        input_binding: InputBinding::Whole,
        authority: Some(authority),
        kind: ContextKind::Snapshot {
            isolation: SnapshotIsolation::Strict,
        },
        prefix_scope: PrefixScope::Private,
        compaction: task.history.compaction_policy(),
        required_from_entry_id,
        fixed,
        history: history_entries,
        input: CallInput::Text(String::new()),
    };
    let request = nekos_inference::types::StructuredRequest {
        name: "expression_task_recognition_v1".into(),
        instructions,
        input: CallInput::Text(String::new()),
        logical_context: Some(logical.clone()),
        schema: serde_json::to_value(schemars::schema_for!(policy::Recognition))?,
        options: nekos_inference::types::CallOptions::default(),
    };
    Ok(Some((request, logical)))
}

fn request(
    task: &TaskConfig<TaskChecked>,
    scope: &TurnContext<'_>,
    narrative: &str,
    world: &str,
    expected: BTreeMap<String, BTreeSet<String>>,
    target: RequestTarget,
) -> Result<Request> {
    #[derive(serde::Serialize)]
    struct SourceHistoryEntry<'a> {
        time: &'a str,
        input: &'a str,
        narrative: &'a str,
    }
    #[derive(serde::Serialize)]
    struct TaskMetadata<'a> {
        classify: &'a BTreeMap<String, BTreeSet<String>>,
        time: &'a str,
        speech: BTreeMap<&'a str, &'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        world: Option<&'a str>,
    }
    #[derive(serde::Serialize)]
    struct SourceFingerprint<'a> {
        player: &'a str,
        scene: Option<&'a str>,
        world: Option<&'a str>,
        history: &'a [SourceHistoryEntry<'a>],
        time: &'a str,
        input: &'a str,
        speech: &'a BTreeMap<String, String>,
        candidate: Option<&'a str>,
    }
    let speech = policy::speech(
        &task.ruleset,
        narrative,
        &scope.context.session.player_character,
    );
    let expected_actors: BTreeSet<&str> = expected
        .values()
        .flat_map(|actors| actors.iter().map(String::as_str))
        .collect();
    let (_, instructions) = render_task_instructions(task, &scope.context.session.player_character)?;
    let filtered_speech: BTreeMap<&str, &str> = speech
        .iter()
        .filter(|(actor, _)| expected_actors.contains(actor.as_str()))
        .map(|(actor, text)| (actor.as_str(), text.as_str()))
        .collect();
    let (prior, time, input) = match &target {
        RequestTarget::Candidate => (
            scope.context.transcript.as_slice(),
            scope.context.current_time.as_str(),
            scope.input,
        ),
        RequestTarget::Historical { history_index, .. } => {
            let (prior, selected) = scope.context.transcript.split_at(*history_index);
            let turn = &selected[0].turn;
            (prior, turn.end_time.as_str(), turn.user_input.as_str())
        }
    };
    let recent = crate::components::context::recent_slice(prior, task.context.recent_turns);
    let source_history: Vec<_> = recent
        .iter()
        .map(|t| SourceHistoryEntry {
            time: &t.turn.end_time,
            input: &t.turn.user_input,
            narrative: &t.narrative,
        })
        .collect();
    let scene = task
        .context
        .scene
        .then_some(scope.context.scene_context.as_str());
    let world_opt = (task.context.world == WorldMode::Review).then_some(world);
    let candidate = task.context.include_target_narrative.then_some(narrative);
    // Keep SourceFingerprint bound strictly to the deterministic logical context
    // (`recent_turns` window + target turn), decoupled from physical compaction prefixes.
    let source = configuration_fingerprint(&SourceFingerprint {
        player: &scope.context.session.player_character,
        scene,
        world: world_opt,
        history: &source_history,
        time,
        input,
        speech: &speech,
        candidate,
    });
    let metadata = TaskMetadata {
        classify: &expected,
        time,
        speech: filtered_speech,
        world: world_opt,
    };
    let mut sections = Vec::with_capacity(2);
    sections.push(format!("## task\n{}", serde_json::to_string(&metadata)?));
    let mut current_section = format!("## current\n\n[input]\n{input}");
    if let Some(candidate) = candidate {
        let _ = write!(current_section, "\n\n[candidate]\n{candidate}");
    }
    sections.push(current_section);
    let rendered_input = sections.join("\n\n");
    let (lane, historical_turn_id) = match &target {
        RequestTarget::Candidate => (format!("expression_task:{}:current", task.id), None),
        RequestTarget::Historical { turn_id, .. } => (
            format!("expression_task:{}:history:{turn_id}", task.id),
            Some(turn_id.clone()),
        ),
    };
    let eligible_prior = if task.context.recent_turns == 0 {
        &[]
    } else {
        prior
    };
    let fixed = fixed_messages(scene, task.context.recent_turns > 0);
    let history_entries: Vec<_> = eligible_prior
        .iter()
        .map(crate::components::context::render_history_entry)
        .collect();
    let required_from_entry_id = recent.first().map(|t| t.turn.id.clone());
    let ids = eligible_prior
        .iter()
        .map(|t| t.turn.id.clone())
        .chain(historical_turn_id.iter().cloned())
        .collect();
    let mut authority = crate::components::context::authority_for_turn_ids(
        scope.context,
        scope.attempt_id,
        scope.request_id,
        &lane,
        ids,
    );
    if let Some(head) = historical_turn_id {
        authority.parent_turn_id = Some(head);
    }
    let context = LogicalContext {
        input_binding: InputBinding::Whole,
        authority: Some(authority),
        kind: ContextKind::Snapshot {
            isolation: SnapshotIsolation::Strict,
        },
        prefix_scope: PrefixScope::Private,
        compaction: task.history.compaction_policy(),
        required_from_entry_id,
        fixed,
        history: history_entries,
        input: CallInput::Text(rendered_input),
    };
    Ok(Request {
        context,
        instructions,
        source,
        target,
        expected,
        speech,
    })
}
fn applicable(
    task: &TaskConfig<TaskChecked>,
    speech: &BTreeMap<String, String>,
) -> BTreeMap<String, BTreeSet<String>> {
    task.ruleset
        .rules
        .iter()
        .filter(|r| r.enabled)
        .filter_map(|r| {
            let actors: BTreeSet<_> = r
                .actors
                .iter()
                .filter(|a| speech.contains_key(*a))
                .cloned()
                .collect();
            (!actors.is_empty()).then(|| (r.id.clone(), actors))
        })
        .collect()
}
fn task_namespace(
    task: &TaskConfig<TaskChecked>,
    client: &dyn nekos_inference::types::StructuredClient,
) -> String {
    let definitions: Vec<_> = task
        .ruleset
        .rules
        .iter()
        .map(|r| {
            json!({
                "id": r.id,
                "enabled": r.enabled,
                "actors": r.actors,
                "definition": r.definition
            })
        })
        .collect();
    format!(
        "nekos.expression-tasks/v1/{}",
        configuration_fingerprint(&json!({
            "task": task.id,
            "client_identity": client.cache_identity(),
            "backend": client.backend_name(),
            "model": client.model_name(),
            "instructions": task.instructions,
            "context": task.context,
            "speakers": task.ruleset.speakers,
            "aliases": task.ruleset.aliases,
            "rules": definitions
        }))
    )
}

fn cache_covers_expected(entry: &CacheEntry, req: &Request) -> bool {
    entry.source == req.source
        && req.expected.iter().all(|(rule, actors)| {
            actors.iter().all(|actor| {
                entry
                    .labels
                    .iter()
                    .any(|label| &label.rule_id == rule && &label.actor == actor)
            })
        })
}

impl Prepared {
    pub fn take_requests(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.requests)
    }
    pub async fn accept(
        &mut self,
        storage: &Storage,
        request: Request,
        recognition: Recognition,
    ) -> Result<()> {
        let labels = request.labels(recognition)?;
        let entry = CacheEntry {
            source: request.source,
            labels: labels.clone(),
        };
        match request.target {
            RequestTarget::Historical {
                turn_id,
                history_index,
            } => {
                self.history[history_index] = labels;
                if self.cacheable {
                    persistence::save(storage, &self.namespace, &turn_id, &entry).await?;
                }
            }
            RequestTarget::Candidate => {
                self.candidate = labels;
                if self.cacheable {
                    self.candidate_cache = Some(CandidateCache {
                        namespace: self.namespace.clone(),
                        narrative: self.narrative.clone(),
                        entry,
                    });
                }
            }
        }
        Ok(())
    }
    pub fn finish(
        self,
        task: &TaskConfig<TaskChecked>,
        boundary: &str,
        player: &str,
    ) -> (policy::Decision, Option<CandidateCache>) {
        (
            policy::decide(task, &self.history, &self.candidate, boundary, player),
            self.candidate_cache,
        )
    }
    pub async fn new(
        task: &TaskConfig<TaskChecked>,
        client: &dyn nekos_inference::types::StructuredClient,
        storage: &Storage,
        scope: &TurnContext<'_>,
        narrative: &str,
        world: &str,
    ) -> Result<Self> {
        let current = prepare_current(task, scope, narrative, world)?;
        let namespace = task_namespace(task, client);
        let speeches: Vec<_> = scope
            .context
            .transcript
            .iter()
            .map(|t| {
                policy::speech(
                    &task.ruleset,
                    &t.narrative,
                    &scope.context.session.player_character,
                )
            })
            .collect();
        let selection = policy::history_selection(task, &speeches);
        let mut result = Self {
            namespace,
            cacheable: client.cache_identity().is_some(),
            history: vec![vec![]; speeches.len()],
            requests: vec![],
            candidate: vec![],
            candidate_cache: None,
            narrative: narrative.into(),
        };
        for (i, expected) in selection {
            let target = &scope.context.transcript[i];
            let historical_world = if task.context.world == WorldMode::Review {
                let mut boundary = scope.context.session.boundary();
                boundary.head = Some(target.turn.id.clone());
                let state =
                    crate::components::planning::persistence::planning_state(storage, &boundary)
                        .await?;
                serde_json::to_string(&state.review_view(i + 1, &[]))?
            } else {
                String::new()
            };
            let req = request(
                task,
                scope,
                &target.narrative,
                &historical_world,
                expected,
                RequestTarget::Historical {
                    turn_id: target.turn.id.clone(),
                    history_index: i,
                },
            )?;
            if result.cacheable
                && let Some(entry) =
                    persistence::read(storage, &result.namespace, &target.turn.id).await?
                && cache_covers_expected(&entry, &req)
            {
                result.history[i] = entry.labels;
            } else {
                result.requests.push(req);
            }
        }
        result.requests.push(current);
        Ok(result)
    }
}

/// Offline tools use the same request builder and acceptance boundary as production.
pub fn prepare_current(
    task: &TaskConfig<TaskChecked>,
    scope: &TurnContext<'_>,
    narrative: &str,
    world: &str,
) -> Result<Request> {
    if task.context.world == WorldMode::Review && world.trim().is_empty() {
        return Err(Error::InvalidConfiguration(
            "expression task requires explicit review world input".into(),
        )
        .into());
    }
    let speech = policy::speech(
        &task.ruleset,
        narrative,
        &scope.context.session.player_character,
    );
    request(
        task,
        scope,
        narrative,
        world,
        applicable(task, &speech),
        RequestTarget::Candidate,
    )
}

#[cfg(test)]
mod tests;
