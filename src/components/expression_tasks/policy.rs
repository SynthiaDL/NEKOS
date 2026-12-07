//! Turn-based labels and deterministic, independently configured suppression scopes.
use super::config::{DecisionConfig, Eligibility, Rule, RuleSet, TaskChecked, TaskConfig};
use rand::{Rng, SeedableRng};
use serde::Serialize;
use std::borrow::Borrow;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

/// Validated turn-level expression label produced only by the `expression_tasks` boundary.
///
/// ```compile_fail
/// use nekos::components::expression_tasks::policy::Label;
/// fn deserialize_label(raw: &str) -> Label {
///     serde_json::from_str(raw).unwrap()
/// }
/// ```
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Label {
    rule_id: String,
    actor: String,
    present: bool,
    evidence: String,
}

impl Label {
    pub(super) fn checked(
        rule_id: String,
        actor: String,
        present: bool,
        evidence: String,
    ) -> crate::components::error::Result<Self> {
        if rule_id.trim().is_empty()
            || actor.trim().is_empty()
            || (present && evidence.trim().is_empty())
            || (!present && !evidence.is_empty())
        {
            return Err(crate::components::error::Error::InvalidModelOutput(
                "expression label requires non-empty rule_id/actor and consistent present/evidence"
                    .into(),
            ));
        }
        Ok(Self {
            rule_id,
            actor,
            present,
            evidence,
        })
    }

    pub fn rule_id(&self) -> &str {
        &self.rule_id
    }

    pub fn actor(&self) -> &str {
        &self.actor
    }

    pub fn present(&self) -> bool {
        self.present
    }

    pub fn evidence(&self) -> &str {
        &self.evidence
    }
}
/// All speech by a speaker in this turn, with action spans excluded.
pub fn speech(rules: &RuleSet, narrative: &str, player: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::<String, String>::new();
    let player = rules
        .canonical(player.trim())
        .unwrap_or_else(|| player.trim());
    for line in narrative.lines() {
        let Some((name, text)) = crate::components::prompt::split_dialogue_line(line) else {
            continue;
        };
        let Some(actor) = rules.canonical(name) else {
            continue;
        };
        if actor == player {
            continue;
        }
        let mut action = false;
        let text: String = text
            .chars()
            .filter(|c| {
                if *c == '*' {
                    action = !action;
                    false
                } else {
                    !action
                }
            })
            .collect();
        if !text.trim().is_empty() {
            let entry = out.entry(actor.into()).or_default();
            if !entry.is_empty() {
                entry.push('\n');
            }
            entry.push_str(text.trim());
        }
    }
    out
}
pub type Selection = BTreeMap<usize, BTreeMap<String, BTreeSet<String>>>;

fn select_history_tail<T, F>(
    task: &TaskConfig<TaskChecked>,
    turn_count: usize,
    mut speech_at: F,
    mut on_selected: impl FnMut(usize, T),
) -> Selection
where
    T: Borrow<BTreeMap<String, String>>,
    F: FnMut(usize) -> T,
{
    struct ActiveGroup<'a> {
        rule_id: &'a str,
        actors: &'a [String],
        start_index: usize,
        remaining: usize,
    }
    let mut active = Vec::new();
    for r in task.ruleset.rules.iter().filter(|r| r.enabled) {
        if let DecisionConfig::Frequency { groups } = &r.decision {
            for g in groups {
                if g.speaking_turn_window > 0 {
                    active.push(ActiveGroup {
                        rule_id: &r.id,
                        actors: &g.actors,
                        start_index: g.horizon.start_index(turn_count),
                        remaining: g.speaking_turn_window,
                    });
                }
            }
        }
    }
    let mut selected = Selection::new();
    for i in (0..turn_count).rev() {
        if !active.iter().any(|g| g.remaining > 0 && i >= g.start_index) {
            break;
        }
        let turn_speech = speech_at(i);
        let speech_map = turn_speech.borrow();
        let mut turn_selected = false;
        for g in &mut active {
            if g.remaining == 0 || i < g.start_index {
                continue;
            }
            if g.actors.iter().any(|actor| speech_map.contains_key(actor)) {
                g.remaining -= 1;
                turn_selected = true;
                let rule_entry = selected
                    .entry(i)
                    .or_default()
                    .entry(g.rule_id.to_owned())
                    .or_default();
                for actor in g.actors {
                    if speech_map.contains_key(actor) {
                        rule_entry.insert(actor.clone());
                    }
                }
            }
        }
        if turn_selected {
            on_selected(i, turn_speech);
        }
    }
    selected
}

/// Select only samples consumed by an enabled policy. No rule-name dispatch.
pub fn history_selection(
    task: &TaskConfig<TaskChecked>,
    turns: &[BTreeMap<String, String>],
) -> Selection {
    select_history_tail(task, turns.len(), |i| &turns[i], |_, _| {})
}

/// Tail-first lazy selection that computes speech only until every active group has
/// gathered its speaking window or reached its lookback horizon.
pub(super) fn select_history_lazy<F>(
    task: &TaskConfig<TaskChecked>,
    turn_count: usize,
    speech_at: F,
) -> (Selection, BTreeMap<usize, BTreeMap<String, String>>)
where
    F: FnMut(usize) -> BTreeMap<String, String>,
{
    let mut speeches = BTreeMap::new();
    let selection = select_history_tail(task, turn_count, speech_at, |i, speech| {
        speeches.insert(i, speech);
    });
    (selection, speeches)
}
#[derive(Debug, Serialize)]
pub struct Gate {
    pub rule_id: String,
    pub actor: String,
    pub probability: f64,
    pub roll: f64,
    pub disallowed: bool,
    pub requires_revision: bool,
    pub evidence: String,
}
#[derive(Debug, Serialize)]
pub struct Decision {
    pub task_id: String,
    pub gates: Vec<Gate>,
    pub repair: String,
    pub preservation: String,
}
impl Decision {
    pub fn requires_revision(&self) -> bool {
        self.gates.iter().any(|g| g.requires_revision)
    }
}
fn probability(count: usize, samples: usize, minimum: usize, allowance: usize, step: f64) -> f64 {
    if samples < minimum {
        0.0
    } else {
        (f64::from(
            u32::try_from(count.saturating_sub(allowance)).expect("bounded expression window"),
        ) * step)
            .min(1.0)
    }
}
pub fn decide(
    task: &TaskConfig<TaskChecked>,
    history: &[Vec<Label>],
    candidate: &[Label],
    boundary: &str,
    player: &str,
) -> Decision {
    let mut out = Decision {
        task_id: task.id.clone(),
        gates: vec![],
        repair: String::new(),
        preservation: String::new(),
    };
    let canonical_player = task
        .ruleset
        .canonical(player.trim())
        .unwrap_or_else(|| player.trim());
    for r in task.ruleset.rules.iter().filter(|r| r.enabled) {
        for actor in r
            .actors
            .iter()
            .filter(|actor| actor.as_str() != canonical_player)
        {
            let current = candidate
                .iter()
                .find(|l| l.rule_id == r.id && &l.actor == actor);
            let p = actor_probability(r, actor, history);
            let seed = xxhash_rust::xxh3::xxh3_64(
                &serde_json::to_vec(&("expression-tasks-v1", boundary, &task.id, &r.id, actor))
                    .expect("serializable seed"),
            );
            let roll = rand::rngs::StdRng::seed_from_u64(seed).random::<f64>();
            let disallowed = roll < p;
            let hit = current.is_some_and(|l| l.present);
            let evidence = current.map_or(String::new(), |l| l.evidence.clone());
            if disallowed {
                if hit {
                    let _ = write!(
                        out.repair,
                        "\n[{} / {}] {}\n原句：{}\n{}\n",
                        task.id,
                        r.id,
                        actor,
                        evidence,
                        crate::components::prompt::render_player_character(&r.repair, player)
                    );
                } else {
                    let _ = write!(
                        out.preservation,
                        "\n[{} / {}] {}（{}）：{}\n",
                        task.id,
                        r.id,
                        actor,
                        task.preservation_note.trim(),
                        crate::components::prompt::render_player_character(&r.definition, player)
                    );
                }
            }
            out.gates.push(Gate {
                rule_id: r.id.clone(),
                actor: actor.clone(),
                probability: p,
                roll,
                disallowed,
                requires_revision: disallowed && hit,
                evidence,
            });
        }
    }
    out
}

fn actor_probability(r: &Rule, actor: &String, history: &[Vec<Label>]) -> f64 {
    let mut p: f64 = 0.0;
    match &r.decision {
        DecisionConfig::Always => p = 1.0,
        DecisionConfig::Frequency { groups } => {
            for g in groups.iter().filter(|g| g.actors.contains(actor)) {
                let samples: Vec<Vec<_>> = g
                    .horizon
                    .select(history)
                    .iter()
                    .rev()
                    .map(|ls| {
                        ls.iter()
                            .filter(|l| l.rule_id == r.id && g.actors.contains(&l.actor))
                            .collect::<Vec<_>>()
                    })
                    .filter(|ls| !ls.is_empty())
                    .take(g.speaking_turn_window)
                    .collect();
                if matches!(g.eligibility, Eligibility::HistoricalOccurrence)
                    && !samples
                        .iter()
                        .flatten()
                        .any(|l| &l.actor == actor && l.present)
                {
                    continue;
                }
                p = p.max(probability(
                    samples
                        .iter()
                        .filter(|ls| ls.iter().any(|l| l.present))
                        .count(),
                    samples.len(),
                    g.minimum_samples,
                    g.allowed_hits,
                    g.probability_step,
                ));
            }
        }
    }
    p
}
