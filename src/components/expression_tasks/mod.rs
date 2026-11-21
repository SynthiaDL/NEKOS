//! Configured expression classification, source-bound caching and turn-based decisions.
pub mod client;
pub mod config;
pub mod persistence;
pub mod policy;
use crate::{
    Result,
    components::{
        context::{StoryContext, TurnContext},
        error::Error,
    },
};
use config::{TaskChecked, TaskConfig, WorldMode};
use nekos_inference::{
    ContextKind, InputBinding, LogicalContext,
    types::{CallInput, ModelContent, configuration_fingerprint},
};
use nekos_storage::Storage;
use persistence::CacheEntry;
use policy::{Label, Recognition};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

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
fn request(
    task: &TaskConfig<TaskChecked>,
    scope: &TurnContext<'_>,
    narrative: &str,
    world: &str,
    expected: BTreeMap<String, BTreeSet<String>>,
    target: RequestTarget,
) -> Result<Request> {
    #[derive(serde::Serialize)]
    struct RuleDefinition<'a> {
        id: &'a str,
        actors: &'a [String],
        definition: String,
    }
    #[derive(serde::Serialize)]
    struct HistoryEntry<'a> {
        turn_id: &'a str,
        time: &'a str,
        input: &'a str,
        narrative: &'a str,
    }
    #[derive(serde::Serialize)]
    struct TaskData<'a> {
        rules: Vec<RuleDefinition<'a>>,
        player: &'a str,
        scene: Option<&'a str>,
        world: Option<&'a str>,
        history: Vec<HistoryEntry<'a>>,
        time: &'a str,
        input: &'a str,
        speech: &'a BTreeMap<String, String>,
        candidate: Option<&'a str>,
    }
    #[derive(serde::Serialize)]
    struct TaskEnvelope<'a> {
        target: &'static str,
        data: &'a TaskData<'a>,
        classify: &'a BTreeMap<String, BTreeSet<String>>,
    }
    let speech = policy::speech(
        &task.ruleset,
        narrative,
        &scope.context.session.player_character,
    );
    let definitions: Vec<_> = task
        .ruleset
        .rules
        .iter()
        .filter(|r| r.enabled)
        .map(|r| RuleDefinition {
            id: &r.id,
            actors: &r.actors,
            definition: crate::components::prompt::render_player_character(
                &r.definition,
                &scope.context.session.player_character,
            ),
        })
        .collect();
    let recent = crate::components::context::recent_slice(
        &scope.context.transcript,
        task.context.recent_turns,
    );
    let history: Vec<_> = recent
        .iter()
        .map(|t| HistoryEntry {
            turn_id: &t.turn.id,
            time: &t.turn.end_time,
            input: &t.turn.user_input,
            narrative: &t.narrative,
        })
        .collect();
    let payload = TaskData {
        rules: definitions,
        player: &scope.context.session.player_character,
        scene: task
            .context
            .scene
            .then_some(scope.context.scene_context.as_str()),
        world: (task.context.world == WorldMode::Review).then_some(world),
        history,
        time: &scope.context.current_time,
        input: scope.input,
        speech: &speech,
        candidate: task.context.include_target_narrative.then_some(narrative),
    };
    let source = configuration_fingerprint(&payload);
    let instructions = crate::components::prompt::render_player_character(
        &task.instructions,
        &scope.context.session.player_character,
    );
    let (lane, historical_turn_id) = match &target {
        RequestTarget::Candidate => (format!("expression_task:{}:current", task.id), None),
        RequestTarget::Historical { turn_id, .. } => (
            format!("expression_task:{}:history:{turn_id}", task.id),
            Some(turn_id.clone()),
        ),
    };
    let ids = recent
        .iter()
        .map(|t| t.turn.id.clone())
        .chain(historical_turn_id)
        .collect();
    let context = LogicalContext {
        authority: Some(crate::components::context::authority_for_turn_ids(
            scope.context,
            scope.attempt_id,
            scope.request_id,
            &lane,
            ids,
        )),
        kind: ContextKind::Snapshot,
        base_scope: None,
        input_binding: InputBinding::Whole,
        fixed: vec![],
        history: Vec::<ModelContent>::new(),
        input: CallInput::Text(serde_json::to_string(&TaskEnvelope {
            target: "current",
            data: &payload,
            classify: &expected,
        })?),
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
            let mut session = scope.context.session.clone();
            session.last_turn_id = Some(target.turn.id.clone());
            let historical = StoryContext {
                session,
                current_time: target.turn.end_time.clone(),
                scene_context: scope.context.scene_context.clone(),
                transcript: scope.context.transcript[..i].to_vec(),
            };
            let historical_world = if task.context.world == WorldMode::Review {
                let state = crate::components::planning::persistence::planning_state(
                    storage,
                    &historical.session.boundary(),
                )
                .await?;
                serde_json::to_string(&state.review_view(i + 1, &[]))?
            } else {
                String::new()
            };
            let hscope = TurnContext::new(
                &historical,
                &target.turn.user_input,
                scope.request_id,
                scope.attempt_id,
            );
            let req = request(
                task,
                &hscope,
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
