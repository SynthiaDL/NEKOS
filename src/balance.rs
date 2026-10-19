//! Runtime balance of shared registers and narrative functions (see docs/voice-stance-balance.md).
//! Relation recognition is retained; positive absence-based supplements are no longer run.
//!
//! Every committed speech block is recognized once and its labels are cached per turn. All
//! suppression decisions read stored labels and deterministic seeds only, using recent
//! per-speaker and all-speaker category frequency. Legacy supplement helpers and catalog
//! fields remain for compatibility and historical probes, not the live review pipeline.
use crate::{Error, Result};
use rand::{Rng, SeedableRng, rngs::StdRng};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

pub const INPUT_MARKER: &str = "\n\nRuntime 台词识别数据：\n";

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RawConfig {
    pub enabled: bool,
    /// Per-speaker window of recent labeled speech blocks.
    pub window: usize,
    /// Below this many blocks of a speaker, her frequency is not judged.
    pub min_window: usize,
    /// All-speaker window for categories with a `total_limit`.
    pub total_window: usize,
    pub rejection_step: f64,
    /// Committed turns looked back for windows and absences; unlabeled ones are recognized.
    pub horizon_turns: usize,
    pub catalog_file: PathBuf,
}
impl Default for RawConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            window: 8,
            min_window: 4,
            total_window: 32,
            rejection_step: 0.25,
            horizon_turns: 12,
            catalog_file: PathBuf::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Config {
    pub window: usize,
    pub min_window: usize,
    pub total_window: usize,
    pub rejection_step: f64,
    pub horizon_turns: usize,
    pub catalog: Catalog,
    /// Identity of the recognition definitions; cached labels of another version are ignored.
    pub version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    pub speakers: Vec<String>,
    #[serde(default)]
    pub aliases: BTreeMap<String, String>,
    pub recognition: String,
    pub categories: Vec<Category>,
    pub relations: Vec<Relation>,
    /// Gate question; `{actor}`, `{target}` and `{stance}` are filled per relation.
    pub gate: String,
    /// Sign block appended to the Writer input; `{signs}` receives the JSON list.
    pub sign: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Category {
    pub id: String,
    pub definition: String,
    /// Blocks allowed in a speaker's window before rejection becomes possible.
    pub limit: usize,
    /// Blocks allowed in the all-speaker window, so suppression cannot just rotate speakers.
    #[serde(default)]
    pub total_limit: Option<usize>,
    /// Speakers the category applies to; empty means every listed speaker.
    #[serde(default)]
    pub speakers: Vec<String>,
    /// A character violation rather than a frequency drift: every occurrence is revised.
    #[serde(default)]
    pub always: bool,
    pub repair: String,
}
impl Category {
    fn applies_to(&self, speaker: &str) -> bool {
        self.speakers.is_empty() || self.speakers.iter().any(|s| s == speaker)
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Relation {
    pub id: String,
    pub actor: String,
    pub target: String,
    pub definition: String,
    pub stance: String,
    pub min_absent: usize,
    pub supplement_step: f64,
    pub cap: f64,
}

impl Config {
    pub fn load(base: &Path, raw: &RawConfig) -> Result<Option<Self>> {
        if !raw.enabled {
            return Ok(None);
        }
        let path = base.join(&raw.catalog_file);
        let text = std::fs::read_to_string(&path).map_err(|error| {
            Error::InvalidPromptConfig(format!("cannot read {}: {error}", path.display()))
        })?;
        let catalog: Catalog = serde_json::from_str(&text)
            .map_err(|error| Error::InvalidPromptConfig(format!("balance catalog: {error}")))?;
        let version = {
            let definitions = serde_json::json!({
                "speakers": catalog.speakers, "aliases": catalog.aliases,
                "recognition": catalog.recognition,
                "categories": catalog.categories.iter().map(|c| (&c.id, &c.definition)).collect::<Vec<_>>(),
                "relations": catalog.relations.iter().map(|r| (&r.id, &r.actor, &r.definition)).collect::<Vec<_>>(),
            });
            let digest = Sha256::digest(definitions.to_string());
            format!("balance-v1:{}", hex(&digest[..8]))
        };
        let config = Self {
            window: raw.window,
            min_window: raw.min_window,
            total_window: raw.total_window,
            rejection_step: raw.rejection_step,
            horizon_turns: raw.horizon_turns,
            catalog,
            version,
        };
        config.validate()?;
        Ok(Some(config))
    }

    pub fn validate(&self) -> Result<()> {
        let bad = |detail: &str| Err(Error::InvalidPromptConfig(format!("balance: {detail}")));
        if self.window == 0
            || self.window > 100
            || self.min_window > self.window
            || self.total_window < self.window
            || self.horizon_turns == 0
            || self.horizon_turns > 100
            || !self.rejection_step.is_finite()
            || self.rejection_step <= 0.0
            || self.rejection_step > 1.0
        {
            return bad(
                "requires window 1..100, min_window <= window <= total_window, horizon 1..100 and rejection_step (0,1]",
            );
        }
        let c = &self.catalog;
        let speakers: BTreeSet<_> = c.speakers.iter().collect();
        if speakers.is_empty()
            || speakers.len() != c.speakers.len()
            || c.aliases.values().any(|v| !speakers.contains(v))
            || c.recognition.trim().is_empty()
            || !c.sign.contains("{signs}")
        {
            return bad(
                "needs distinct speakers, aliases onto them, recognition text and a {signs} placeholder",
            );
        }
        let mut ids = BTreeSet::new();
        for category in &c.categories {
            if !ids.insert(category.id.as_str())
                || category.definition.trim().is_empty()
                || category.repair.trim().is_empty()
            {
                return bad("categories need unique ids, definitions and repairs");
            }
        }
        for relation in &c.relations {
            if !ids.insert(relation.id.as_str())
                || !speakers.contains(&relation.actor)
                || !speakers.contains(&relation.target)
                || relation.actor == relation.target
                || relation.definition.trim().is_empty()
                || relation.stance.trim().is_empty()
                || !(0.0..=1.0).contains(&relation.supplement_step)
                || !(0.0..=1.0).contains(&relation.cap)
            {
                return bad(
                    "relations need unique ids, two different listed speakers, definition, stance and step/cap in [0,1]",
                );
            }
        }
        Ok(())
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut text, b| {
        let _ = write!(text, "{b:02x}");
        text
    })
}

/// One spoken block of a cat-girl, without *action* text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Speech {
    /// Order among the turn's recognized speech blocks.
    pub index: usize,
    pub speaker: String,
    pub text: String,
    /// Up to three preceding lines, for the recognizer only.
    pub context: Vec<String>,
}

/// Cached recognition of one speech block.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Label {
    pub index: usize,
    pub speaker: String,
    pub categories: Vec<String>,
    pub relations: Vec<String>,
}

fn strip_actions(text: &str) -> String {
    let mut action = false;
    text.chars()
        .filter(|c| {
            if *c == '*' {
                action = !action;
                false
            } else {
                !action
            }
        })
        .collect::<String>()
        .trim()
        .to_owned()
}

impl Catalog {
    fn speaker(&self, name: &str) -> Option<&str> {
        self.speakers
            .iter()
            .find(|s| s.as_str() == name)
            .map(String::as_str)
            .or_else(|| self.aliases.get(name).map(String::as_str))
    }

    /// Listed speakers' spoken blocks; the player's own character is never recognized.
    pub fn speeches(&self, narrative: &str, player: &str) -> Vec<Speech> {
        let player = self.speaker(player).unwrap_or(player);
        let lines: Vec<_> = narrative.lines().filter(|l| !l.trim().is_empty()).collect();
        let mut result = Vec::new();
        for (i, line) in lines.iter().enumerate() {
            let Some((name, text)) = line.trim_start().split_once(['：', ':']) else {
                continue;
            };
            let Some(speaker) = self.speaker(name.trim()) else {
                continue;
            };
            let text = strip_actions(text);
            if speaker == player || text.is_empty() {
                continue;
            }
            result.push(Speech {
                index: result.len(),
                speaker: speaker.to_owned(),
                text,
                context: lines[i.saturating_sub(3)..i]
                    .iter()
                    .map(|l| strip_actions(l))
                    .filter(|l| !l.is_empty())
                    .collect(),
            });
        }
        result
    }

    /// Question for the recognition lane: the shared definitions plus every listed relation.
    pub fn recognition_question(&self) -> String {
        let mut text = self.recognition.trim().to_owned();
        text.push_str("\n\n## 共享类别（categories）\n");
        for c in &self.categories {
            if c.speakers.is_empty() {
                let _ = writeln!(text, "- {}：{}", c.id, c.definition.trim());
            } else {
                let _ = writeln!(
                    text,
                    "- {}（只标在{}的台词上）：{}",
                    c.id,
                    c.speakers.join("、"),
                    c.definition.trim()
                );
            }
        }
        text.push_str("\n## 关系立场（relations，只标在对应说话者的台词上）\n");
        for r in &self.relations {
            let _ = writeln!(
                text,
                "- {}（{} → {}）：{}",
                r.id,
                r.actor,
                r.target,
                r.definition.trim()
            );
        }
        text
    }

    pub fn gate_question(&self, relation: &Relation) -> String {
        self.gate
            .replace("{actor}", &relation.actor)
            .replace("{target}", &relation.target)
            .replace("{stance}", &relation.stance)
    }

    pub fn sign(&self, relation: &Relation) -> String {
        let signs = serde_json::json!([{
            "actor": relation.actor, "counterpart": relation.target, "stance": relation.stance
        }]);
        self.sign.replace("{signs}", &signs.to_string())
    }
}

/// Model output of the recognition lane.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Recognition {
    pub items: Vec<RecognizedItem>,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RecognizedItem {
    pub id: String,
    pub categories: Vec<String>,
    pub relations: Vec<String>,
}

/// Labels of committed turns by turn id, and of the candidate.
pub type Split = (BTreeMap<String, Vec<Label>>, Vec<Label>);

/// Speech blocks to recognize in one call, keyed by committed turn id (`None` = candidate).
#[derive(Debug, Default)]
pub struct Request {
    pub items: Vec<(Option<String>, Speech)>,
}
#[derive(Serialize)]
struct WireItem<'a> {
    id: String,
    speaker: &'a str,
    context: &'a [String],
    line: &'a str,
}
impl Request {
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
    fn id(index: usize) -> String {
        format!("u{index}")
    }
    pub fn input(&self) -> Result<String> {
        let items: Vec<_> = self
            .items
            .iter()
            .enumerate()
            .map(|(i, (_, s))| WireItem {
                id: Self::id(i),
                speaker: &s.speaker,
                context: &s.context,
                line: &s.text,
            })
            .collect();
        Ok(format!("{INPUT_MARKER}{}", serde_json::to_string(&items)?))
    }

    /// Validate a recognition against this request and split it into committed-turn labels
    /// and candidate labels.
    pub fn labels(&self, recognition: &Recognition, catalog: &Catalog) -> Result<Split> {
        let invalid =
            |detail: String| Error::InvalidModelOutput(format!("balance recognition: {detail}"));
        let categories: BTreeSet<_> = catalog.categories.iter().map(|c| c.id.as_str()).collect();
        let mut seen = BTreeSet::new();
        let mut by_id = BTreeMap::new();
        for item in &recognition.items {
            if !seen.insert(item.id.as_str()) {
                return Err(invalid(format!("duplicate item {}", item.id)));
            }
            by_id.insert(item.id.as_str(), item);
        }
        let mut turns: BTreeMap<String, Vec<Label>> = BTreeMap::new();
        let mut candidate = Vec::new();
        for (i, (turn, speech)) in self.items.iter().enumerate() {
            let id = Self::id(i);
            let item = by_id
                .remove(id.as_str())
                .ok_or_else(|| invalid(format!("missing item {id}")))?;
            let mut item_categories = item.categories.clone();
            item_categories.sort();
            item_categories.dedup();
            if let Some(unknown) = item_categories
                .iter()
                .find(|c| !categories.contains(c.as_str()))
            {
                return Err(invalid(format!("unknown category {unknown} on {id}")));
            }
            // A label scoped to other speakers is a recognizer slip, not a reason to fail the turn.
            item_categories.retain(|c| {
                catalog
                    .categories
                    .iter()
                    .any(|k| &k.id == c && k.applies_to(&speech.speaker))
            });
            let mut relations = item.relations.clone();
            relations.sort();
            relations.dedup();
            if let Some(unknown) = relations
                .iter()
                .find(|r| !catalog.relations.iter().any(|k| &&k.id == r))
            {
                return Err(invalid(format!("unknown relation {unknown} on {id}")));
            }
            relations.retain(|r| {
                catalog
                    .relations
                    .iter()
                    .any(|k| &k.id == r && k.actor == speech.speaker)
            });
            let label = Label {
                index: speech.index,
                speaker: speech.speaker.clone(),
                categories: item_categories,
                relations,
            };
            match turn {
                Some(turn) => turns.entry(turn.clone()).or_default().push(label),
                None => candidate.push(label),
            }
        }
        if let Some(extra) = by_id.keys().next() {
            return Err(invalid(format!("unexpected item {extra}")));
        }
        Ok((turns, candidate))
    }
}

fn count_f64(count: usize) -> f64 {
    f64::from(u32::try_from(count).unwrap_or(u32::MAX))
}

fn roll(boundary: &str, actor: &str, id: &str) -> f64 {
    let seed: [u8; 32] = Sha256::digest(format!("balance-v1:{boundary}:{actor}:{id}")).into();
    StdRng::from_seed(seed).random::<f64>()
}

/// Frequency decision for one speaker and shared category of the current candidate.
#[derive(Debug, Clone, Serialize)]
pub struct Suppression {
    pub actor: String,
    pub category: String,
    pub actor_count: usize,
    pub actor_blocks: usize,
    pub total_count: usize,
    pub probability: f64,
    pub roll: f64,
    /// This beat's gate also applies during revisions; never rerolled.
    pub disallowed: bool,
    pub requires_revision: bool,
    pub evidence: Vec<String>,
}

/// A listed relation's absence and draw for this boundary.
#[derive(Debug, Clone, Serialize)]
pub struct Draw {
    pub relation: String,
    pub actor: String,
    pub target: String,
    pub absent: usize,
    pub probability: f64,
    pub roll: f64,
    pub drawn: bool,
    pub skipped: Option<&'static str>,
}

impl Config {
    /// `history` is oldest first, one entry per labeled committed turn of the horizon.
    pub fn suppress(
        &self,
        history: &[Vec<Label>],
        candidate: &[Label],
        speeches: &[Speech],
        boundary: &str,
    ) -> Vec<Suppression> {
        let blocks: Vec<&Label> = history.iter().flatten().collect();
        let total: Vec<&Label> = blocks[blocks.len().saturating_sub(self.total_window)..].to_vec();
        let actors: BTreeSet<&str> = candidate.iter().map(|l| l.speaker.as_str()).collect();
        let mut result = Vec::new();
        for category in &self.catalog.categories {
            let has = |l: &Label| l.categories.contains(&category.id);
            let total_count = total.iter().filter(|l| has(l)).count();
            let total_excess = category
                .total_limit
                .map_or(0, |limit| total_count.saturating_sub(limit));
            for actor in actors.iter().filter(|a| category.applies_to(a)) {
                let own: Vec<&Label> = blocks
                    .iter()
                    .copied()
                    .filter(|l| l.speaker == *actor)
                    .collect();
                let own = &own[own.len().saturating_sub(self.window)..];
                let actor_count = own.iter().filter(|l| has(l)).count();
                let actor_excess = if own.len() < self.min_window {
                    0
                } else {
                    actor_count.saturating_sub(category.limit)
                };
                // The all-speaker limit stops rotation between speakers; it does not reach a
                // speaker with no such block of her own.
                let excess = if actor_count == 0 {
                    actor_excess
                } else {
                    actor_excess.max(total_excess)
                };
                let probability = if category.always {
                    1.0
                } else {
                    (count_f64(excess) * self.rejection_step).min(1.0)
                };
                if probability == 0.0 {
                    continue;
                }
                let roll = roll(boundary, actor, &category.id);
                let disallowed = roll < probability;
                let evidence: Vec<String> = candidate
                    .iter()
                    .filter(|l| l.speaker == *actor && l.categories.contains(&category.id))
                    .filter_map(|l| speeches.iter().find(|s| s.index == l.index))
                    .map(|s| format!("{}：{}", s.speaker, s.text))
                    .collect();
                result.push(Suppression {
                    actor: (*actor).to_owned(),
                    category: category.id.clone(),
                    actor_count,
                    actor_blocks: own.len(),
                    total_count,
                    probability,
                    roll,
                    disallowed,
                    requires_revision: disallowed && !evidence.is_empty(),
                    evidence,
                });
            }
        }
        result
    }

    /// Soft repair text for the categories this beat rejected, or `None`.
    pub fn repair(&self, decisions: &[Suppression]) -> Option<String> {
        let mut text = String::new();
        for category in &self.catalog.categories {
            let rows: Vec<_> = decisions
                .iter()
                .filter(|d| d.category == category.id)
                .collect();
            let evidence: Vec<_> = rows
                .iter()
                .filter(|d| d.requires_revision)
                .flat_map(|d| d.evidence.iter().cloned())
                .collect();
            if !evidence.is_empty() {
                text.push_str(category.repair.trim());
                let _ = writeln!(text, "当前证据：{}", evidence.join("／"));
            }
            let quiet: Vec<_> = rows
                .iter()
                .filter(|d| d.disallowed && !d.requires_revision)
                .map(|d| d.actor.as_str())
                .collect();
            if !quiet.is_empty() {
                let _ = writeln!(
                    text,
                    "本轮 runtime 已禁止{}新增 {} 类台词；修复其他问题时不得新引入，不重新抽签。",
                    quiet.join("、"),
                    category.id
                );
            }
        }
        (!text.is_empty()).then_some(text)
    }

    /// Absence-based draw of at most one relation sign. `directed` actors already received a
    /// new drama direction this turn and get no sign.
    pub fn draw(
        &self,
        history: &[Vec<Label>],
        player: &str,
        directed: &BTreeSet<String>,
        boundary: &str,
    ) -> (Vec<Draw>, Option<&Relation>) {
        let player = self.catalog.speaker(player).unwrap_or(player);
        let mut draws = Vec::new();
        let mut chosen = None;
        for relation in &self.catalog.relations {
            let mut absent = 0;
            for turn in history.iter().rev() {
                if turn
                    .iter()
                    .any(|l| l.speaker == relation.actor && l.relations.contains(&relation.id))
                {
                    break;
                }
                if turn.iter().any(|l| l.speaker == relation.actor)
                    && turn.iter().any(|l| l.speaker == relation.target)
                {
                    absent += 1;
                }
            }
            let probability = if absent < relation.min_absent {
                0.0
            } else {
                (count_f64(absent - relation.min_absent + 1) * relation.supplement_step)
                    .min(relation.cap)
            };
            let skipped = if relation.actor == player || relation.target == player {
                Some("player plays a party of this relation")
            } else if directed.contains(&relation.actor) {
                Some("actor received a new drama direction this turn")
            } else if chosen.is_some() {
                Some("one sign per turn")
            } else {
                None
            };
            let roll = roll(boundary, &relation.actor, &relation.id);
            let hit = skipped.is_none() && roll < probability;
            if hit {
                chosen = Some(relation);
            }
            draws.push(Draw {
                relation: relation.id.clone(),
                actor: relation.actor.clone(),
                target: relation.target.clone(),
                absent,
                probability,
                roll,
                drawn: hit,
                skipped,
            });
        }
        (draws, chosen)
    }
}

#[cfg(test)]
#[allow(clippy::float_cmp)]
mod tests {
    use super::*;

    fn config() -> Config {
        Config::load(
            Path::new("."),
            &RawConfig {
                catalog_file: "prompts/balance.json".into(),
                ..RawConfig::default()
            },
        )
        .unwrap()
        .unwrap()
    }
    fn label(index: usize, speaker: &str, categories: &[&str], relations: &[&str]) -> Label {
        Label {
            index,
            speaker: speaker.into(),
            categories: categories.iter().map(|s| (*s).into()).collect(),
            relations: relations.iter().map(|s| (*s).into()).collect(),
        }
    }

    #[test]
    fn production_catalog_loads_and_versions_definitions() {
        let c = config();
        assert!(c.version.starts_with("balance-v1:"));
        assert!(
            c.catalog
                .recognition_question()
                .contains("vanilla_chocola_fond（香草 → 巧克力）")
        );
        let fond = &c.catalog.relations[0];
        assert!(c.catalog.gate_question(fond).contains("香草对巧克力"));
        assert!(c.catalog.sign(fond).contains("\"actor\":\"香草\""));
    }

    #[test]
    fn speeches_strip_actions_resolve_aliases_and_skip_player_and_narration() {
        let c = config();
        let narrative = "旁白：香草：不是台词。\n水无月时雨：*微笑*早餐好了。\n嘉祥：嗯。\n香草：*点头*\n红豆：快吃。\n巧克力：好喵！";
        let s = c.catalog.speeches(narrative, "嘉祥");
        assert_eq!(
            s.iter()
                .map(|s| (s.index, s.speaker.as_str(), s.text.as_str()))
                .collect::<Vec<_>>(),
            vec![
                (0, "时雨", "早餐好了。"),
                (1, "红豆", "快吃。"),
                (2, "巧克力", "好喵！")
            ]
        );
        assert_eq!(
            s[1].context,
            vec!["水无月时雨：早餐好了。", "嘉祥：嗯。", "香草："]
        );
        assert!(c.catalog.speeches("红豆：嗯。", "红豆").is_empty());
    }

    #[test]
    fn recognition_must_cover_every_item_with_known_labels_of_the_speaker() {
        let c = config();
        let mut request = Request::default();
        request.items.push((
            Some("t1".into()),
            c.catalog.speeches("香草：巧克力最可爱。", "嘉祥").remove(0),
        ));
        request.items.push((
            None,
            c.catalog.speeches("红豆：大家快走。", "嘉祥").remove(0),
        ));
        let item = |id: &str, categories: &[&str], relations: &[&str]| RecognizedItem {
            id: id.into(),
            categories: categories.iter().map(|s| (*s).into()).collect(),
            relations: relations.iter().map(|s| (*s).into()).collect(),
        };
        let valid = Recognition {
            items: vec![
                item("u0", &[], &["vanilla_chocola_fond"]),
                item("u1", &["dispatch"], &[]),
            ],
        };
        let (turns, candidate) = request.labels(&valid, &c.catalog).unwrap();
        assert_eq!(turns["t1"][0].relations, vec!["vanilla_chocola_fond"]);
        assert_eq!(candidate[0].categories, vec!["dispatch"]);
        // Labels scoped to another speaker are dropped, not fatal.
        let slipped = Recognition {
            items: vec![
                item("u0", &[], &[]),
                item("u1", &["vanilla_chocola_expose"], &["vanilla_chocola_fond"]),
            ],
        };
        let (_, candidate) = request.labels(&slipped, &c.catalog).unwrap();
        assert!(candidate[0].categories.is_empty() && candidate[0].relations.is_empty());
        for bad in [
            vec![item("u0", &[], &[])],
            vec![item("u0", &[], &[]), item("u1", &["nope"], &[])],
            vec![item("u0", &[], &[]), item("u1", &[], &["nope"])],
            vec![
                item("u0", &[], &[]),
                item("u1", &[], &[]),
                item("u2", &[], &[]),
            ],
            vec![item("u0", &[], &[]), item("u0", &[], &[])],
        ] {
            assert!(
                request
                    .labels(&Recognition { items: bad }, &c.catalog)
                    .is_err()
            );
        }
    }

    #[test]
    fn suppression_needs_excess_in_the_window_and_candidate_evidence() {
        let c = config();
        let speeches = c.catalog.speeches("红豆：大家快走。\n红豆：嗯。", "嘉祥");
        let candidate = vec![
            label(0, "红豆", &["dispatch"], &[]),
            label(1, "红豆", &[], &[]),
        ];
        // Three earlier blocks are below min_window: never judged.
        let short: Vec<_> = (0..3)
            .map(|i| vec![label(i, "红豆", &["dispatch"], &[])])
            .collect();
        assert!(c.suppress(&short, &candidate, &speeches, "b").is_empty());
        for count in 2..=6 {
            let history: Vec<_> = (0..8)
                .map(|i| {
                    vec![label(
                        0,
                        "红豆",
                        if i < count { &["dispatch"] } else { &[] },
                        &[],
                    )]
                })
                .collect();
            let d = c.suppress(&history, &candidate, &speeches, "b");
            assert_eq!(d.len(), 1);
            assert_eq!(d[0].probability, ((count - 1) as f64 * 0.25).min(1.0));
            assert_eq!(d[0].evidence, vec!["红豆：大家快走。"]);
            assert_eq!(d[0].requires_revision, d[0].roll < d[0].probability);
            let replay = c.suppress(&history, &candidate, &speeches, "b");
            assert_eq!(d[0].roll, replay[0].roll);
        }
        // The all-speaker limit catches rotation between speakers below their own limit.
        let rotated: Vec<_> = ["红豆", "时雨", "椰子", "枫", "桂", "巧克力"]
            .iter()
            .flat_map(|s| {
                (0..4)
                    .map(move |i| vec![label(0, s, if i == 0 { &["dispatch"] } else { &[] }, &[])])
            })
            .collect();
        let d = c.suppress(&rotated, &candidate, &speeches, "b");
        assert_eq!((d[0].actor_count, d[0].total_count), (1, 6));
        assert_eq!(d[0].probability, 0.5);
        let quiet = c.suppress(&rotated, &[label(1, "红豆", &[], &[])], &speeches, "b");
        assert!(!quiet[0].requires_revision);
        // A speaker without a dispatch block of her own is not reached by the all-speaker excess.
        let fresh = c.suppress(
            &rotated,
            &[label(1, "草莓", &["dispatch"], &[])],
            &speeches,
            "b",
        );
        assert!(fresh.is_empty());
        // Character violations are revised on every occurrence, for their speaker only.
        let speeches = c.catalog.speeches("香草：昨天巧克力吃了两份蛋糕。", "嘉祥");
        let expose = [label(0, "香草", &["vanilla_chocola_expose"], &[])];
        let d = c.suppress(&[], &expose, &speeches, "b");
        assert_eq!(d.len(), 1);
        assert!(d[0].requires_revision && d[0].probability == 1.0);
        assert!(c.repair(&d).unwrap().contains("香草揭巧克力的短"));
    }

    #[test]
    fn relation_draw_counts_only_shared_turns_since_the_last_expression() {
        let c = config();
        let none = BTreeSet::new();
        let shared = || vec![label(0, "香草", &[], &[]), label(1, "巧克力", &[], &[])];
        let alone = || vec![label(0, "香草", &[], &[])];
        let fond = || {
            vec![
                label(0, "香草", &[], &["vanilla_chocola_fond"]),
                label(1, "巧克力", &[], &[]),
            ]
        };
        let mut history = vec![shared(), fond(), shared(), alone(), shared()];
        let (draws, _) = c.draw(&history, "嘉祥", &none, "b");
        assert_eq!((draws[0].absent, draws[0].probability), (2, 0.0));
        history.push(shared());
        let (draws, _) = c.draw(&history, "嘉祥", &none, "b");
        assert_eq!((draws[0].absent, draws[0].probability), (3, 0.35));
        history.extend([shared(), shared(), shared()]);
        let (draws, chosen) = c.draw(&history, "嘉祥", &none, "b");
        assert_eq!((draws[0].absent, draws[0].probability), (6, 0.6));
        assert_eq!(chosen.is_some(), draws[0].roll < 0.6);
        let (draws, chosen) = c.draw(&history, "香草", &none, "b");
        assert!(chosen.is_none() && draws[0].skipped.is_some());
        let directed = BTreeSet::from(["香草".to_owned()]);
        assert!(c.draw(&history, "嘉祥", &directed, "b").1.is_none());
        let hits = (0..400)
            .filter(|i| c.draw(&history, "嘉祥", &none, &i.to_string()).1.is_some())
            .count();
        assert!((190..290).contains(&hits), "{hits}");
    }
}
