//! Runtime `expression_frequency` of shared registers and narrative functions (see docs/expression-controls.md).
//! Relation recognition is retained; positive absence-based supplements are no longer run.
//!
//! Every committed speech block is recognized once and its labels are cached per turn. All
//! suppression decisions read stored labels and deterministic seeds only, using recent
//! per-speaker and all-speaker category frequency. Relations are recognition labels only.
use crate::components::error::Error;
use crate::components::error::Result;

use rand::{Rng, SeedableRng, rngs::StdRng};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
};

pub const INPUT_MARKER: &str = "\n\nRuntime 台词识别数据：\n";

#[derive(Debug, Clone)]
pub struct Settings {
    pub speaker_speech_window: usize,
    pub minimum_speech_samples: usize,
    pub total_speech_window: usize,
    pub rejection_step: f64,
    pub horizon_turns: usize,
}

/// `ExpressionFrequency` policy validated and fingerprinted at construction.
///
/// ```compile_fail
/// use nekos::components::`expression_frequency`::policy::Config;
/// fn change_policy(config: &mut Config) {
///     config.speaker_speech_window = 0;
/// }
/// ```
///
/// ```compile_fail
/// use nekos::components::`expression_frequency`::policy::Config;
/// fn change_catalog(config: &mut Config) {
///     config.catalog().relations.clear();
/// }
/// ```
#[derive(Debug, Clone)]
pub struct Config {
    speaker_speech_window: usize,
    minimum_speech_samples: usize,
    total_speech_window: usize,
    rejection_step: f64,
    horizon_turns: usize,
    catalog: Catalog,
    /// Identity of the recognition definitions; cached labels with a different fingerprint are ignored.
    recognition_fingerprint: String,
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
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Category {
    pub id: String,
    pub definition: String,
    /// Blocks allowed in one speaker's speech window before rejection becomes possible.
    pub limit: usize,
    /// Blocks allowed in the all-speaker speech window, so suppression cannot just rotate speakers.
    #[serde(default)]
    pub total_limit: Option<usize>,
    /// Speakers the category applies to; empty means every listed speaker.
    #[serde(default)]
    pub speakers: Vec<String>,
    /// A character violation rather than a frequency drift: every occurrence is revised.
    #[serde(default)]
    #[serde(rename = "always")]
    pub always_requires_revision: bool,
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
}

impl Config {
    pub fn validate_actors(&self, actors: &[String]) -> Result<()> {
        for speaker in &self.catalog.speakers {
            if !actors
                .iter()
                .any(|actor| actor == speaker || self.catalog.aliases.get(actor) == Some(speaker))
            {
                return Err(Error::InvalidConfiguration(format!(
                    "expression_frequency unknown actor {speaker}"
                )));
            }
        }
        Ok(())
    }
    pub fn speaker_speech_window(&self) -> usize {
        self.speaker_speech_window
    }
    pub fn minimum_speech_samples(&self) -> usize {
        self.minimum_speech_samples
    }
    pub fn total_speech_window(&self) -> usize {
        self.total_speech_window
    }
    pub fn rejection_step(&self) -> f64 {
        self.rejection_step
    }
    pub fn horizon_turns(&self) -> usize {
        self.horizon_turns
    }
    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }
    pub fn recognition_fingerprint(&self) -> &str {
        &self.recognition_fingerprint
    }
    /// Return editable inputs; rebuilding validates them and derives a fresh cache identity.
    pub fn into_parts(self) -> (Settings, Catalog) {
        (
            Settings {
                speaker_speech_window: self.speaker_speech_window,
                minimum_speech_samples: self.minimum_speech_samples,
                total_speech_window: self.total_speech_window,
                rejection_step: self.rejection_step,
                horizon_turns: self.horizon_turns,
            },
            self.catalog,
        )
    }
    pub fn from_catalog(settings: &Settings, catalog: Catalog) -> Result<Self> {
        let raw = settings;
        let recognition_fingerprint = {
            let definitions = serde_json::json!({
                "speakers": catalog.speakers, "aliases": catalog.aliases,
                "recognition": catalog.recognition,
                "categories": catalog.categories.iter().map(|c| (&c.id, &c.definition, &c.speakers)).collect::<Vec<_>>(),
                "relations": catalog.relations.iter().map(|r| (&r.id, &r.actor, &r.target, &r.definition)).collect::<Vec<_>>(),
            });
            let digest = Sha256::digest(definitions.to_string());
            format!("balance-v2:{}", hex(&digest[..8]))
        };
        let config = Self {
            speaker_speech_window: raw.speaker_speech_window,
            minimum_speech_samples: raw.minimum_speech_samples,
            total_speech_window: raw.total_speech_window,
            rejection_step: raw.rejection_step,
            horizon_turns: raw.horizon_turns,
            catalog,
            recognition_fingerprint,
        };
        config.validate()?;
        Ok(config)
    }

    fn validate(&self) -> Result<()> {
        let bad = |detail: &str| {
            Err(Error::InvalidConfiguration(format!(
                "expression_frequency: {detail}"
            )))
        };
        if self.speaker_speech_window == 0
            || self.speaker_speech_window > 100
            || self.minimum_speech_samples > self.speaker_speech_window
            || self.total_speech_window < self.speaker_speech_window
            || self.horizon_turns == 0
            || self.horizon_turns > 100
            || !self.rejection_step.is_finite()
            || self.rejection_step <= 0.0
            || self.rejection_step > 1.0
        {
            return bad(
                "requires speaker_speech_window 1..100, minimum_speech_samples <= speaker_speech_window <= total_speech_window, horizon 1..100 and rejection_step (0,1]",
            );
        }
        let c = &self.catalog;
        let speakers: BTreeSet<_> = c.speakers.iter().collect();
        if speakers.is_empty()
            || speakers.iter().any(|speaker| speaker.trim().is_empty())
            || speakers.len() != c.speakers.len()
            || c.aliases.values().any(|v| !speakers.contains(v))
            || c.recognition.trim().is_empty()
        {
            return bad("needs distinct speakers, aliases onto them, recognition text");
        }
        let mut ids = BTreeSet::new();
        for category in &c.categories {
            if category.id.trim().is_empty()
                || !ids.insert(category.id.as_str())
                || category
                    .speakers
                    .iter()
                    .any(|speaker| !speakers.contains(speaker))
                || category.speakers.iter().collect::<BTreeSet<_>>().len()
                    != category.speakers.len()
                || category.definition.trim().is_empty()
                || category.repair.trim().is_empty()
            {
                return bad(
                    "categories need unique nonempty ids, distinct listed speakers, definitions and repairs",
                );
            }
        }
        for relation in &c.relations {
            if relation.id.trim().is_empty()
                || !ids.insert(relation.id.as_str())
                || !speakers.contains(&relation.actor)
                || !speakers.contains(&relation.target)
                || relation.actor == relation.target
                || relation.definition.trim().is_empty()
            {
                return bad("relations need unique ids, two different listed speakers, definition");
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
        let invalid = |detail: String| {
            Error::InvalidModelOutput(format!("expression_frequency recognition: {detail}"))
        };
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
    // This sampling domain is independent of recognition-cache schema versions.
    // Preserve the established draw identity across the component rename.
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

impl Config {
    /// `history` is oldest first, one entry per labeled committed turn of the horizon.
    pub fn suppress<'a>(
        &self,
        history: &[impl AsRef<[Label]>],
        candidate: &[Label],
        speeches: impl IntoIterator<Item = &'a Speech>,
        boundary: &str,
    ) -> Vec<Suppression> {
        let blocks: Vec<&Label> = history.iter().flat_map(AsRef::as_ref).collect();
        let speeches: Vec<_> = speeches.into_iter().collect();
        let total: Vec<&Label> =
            blocks[blocks.len().saturating_sub(self.total_speech_window)..].to_vec();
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
                let own = &own[own.len().saturating_sub(self.speaker_speech_window)..];
                let actor_count = own.iter().filter(|l| has(l)).count();
                let actor_excess = if own.len() < self.minimum_speech_samples {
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
                let probability = if category.always_requires_revision {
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
                .flat_map(|d| d.evidence.iter().map(String::as_str))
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
}

#[cfg(test)]
#[allow(clippy::float_cmp)]
mod tests {
    use super::*;

    fn config() -> Config {
        Config::from_catalog(
            &Settings {
                speaker_speech_window: 8,
                minimum_speech_samples: 4,
                total_speech_window: 32,
                rejection_step: 0.25,
                horizon_turns: 12,
            },
            serde_json::from_str(include_str!("../../../prompts/expression_frequency.json"))
                .unwrap(),
        )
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
    fn suppression_draws_preserve_established_sampling_sequence() {
        // Golden bits measured from the baseline implementation before the cache-v2 change.
        for (boundary, actor, id, expected_bits) in [
            ("b", "红豆", "dispatch", 0x3fec_e8ef_50f4_07b7),
            ("b", "香草", "vanilla_chocola_expose", 0x3fdd_5d59_5965_47a0),
            ("session:turn:42", "枫", "appraisal", 0x3fde_e0d2_797e_89be),
        ] {
            assert_eq!(roll(boundary, actor, id).to_bits(), expected_bits);
        }
    }

    #[test]
    fn production_catalog_loads_and_versions_definitions() {
        let c = config();
        assert!(c.recognition_fingerprint.starts_with("balance-v2:"));
        assert!(
            c.catalog
                .recognition_question()
                .contains("vanilla_chocola_fond（香草 → 巧克力）")
        );
    }

    #[test]
    fn rebuilding_unchanged_policy_preserves_identity_and_invalid_settings_fail() {
        let original = config();
        let fingerprint = original.recognition_fingerprint().to_owned();
        let (mut settings, catalog) = original.into_parts();
        let rebuilt = Config::from_catalog(&settings, catalog.clone()).unwrap();
        assert_eq!(rebuilt.recognition_fingerprint(), fingerprint);
        settings.speaker_speech_window = 0;
        assert!(Config::from_catalog(&settings, catalog).is_err());
    }

    #[test]
    fn catalog_rejects_unknown_category_speakers_and_empty_rule_ids() {
        let (settings, catalog) = config().into_parts();
        let mut invalid = catalog.clone();
        invalid.categories[0].speakers = vec!["unknown".into()];
        assert!(Config::from_catalog(&settings, invalid).is_err());
        let mut invalid = catalog.clone();
        invalid.categories[0].id.clear();
        assert!(Config::from_catalog(&settings, invalid).is_err());
        let mut invalid = catalog;
        invalid.relations[0].id.clear();
        assert!(Config::from_catalog(&settings, invalid).is_err());
    }

    #[test]
    fn relation_target_changes_recognition_cache_identity() {
        let original = config();
        let fingerprint = original.recognition_fingerprint().to_owned();
        let (settings, mut catalog) = original.into_parts();
        let relation = &mut catalog.relations[0];
        relation.target = catalog
            .speakers
            .iter()
            .find(|speaker| **speaker != relation.actor && **speaker != relation.target)
            .unwrap()
            .clone();
        let rebuilt = Config::from_catalog(&settings, catalog).unwrap();
        assert_ne!(rebuilt.recognition_fingerprint(), fingerprint);
    }

    #[test]
    fn category_speaker_scope_changes_recognition_cache_identity() {
        let original = config();
        let fingerprint = original.recognition_fingerprint().to_owned();
        let (settings, mut catalog) = original.into_parts();
        let category = &mut catalog.categories[0];
        if category.speakers.is_empty() {
            category.speakers.push(catalog.speakers[0].clone());
        } else {
            category.speakers.clear();
        }
        let rebuilt = Config::from_catalog(&settings, catalog).unwrap();
        assert_ne!(rebuilt.recognition_fingerprint(), fingerprint);
    }

    #[test]
    fn suppression_policy_changes_preserve_recognition_cache_identity() {
        let original = config();
        let fingerprint = original.recognition_fingerprint().to_owned();
        let (mut settings, mut catalog) = original.into_parts();
        settings.rejection_step = 0.5;
        let category = &mut catalog.categories[0];
        category.limit += 1;
        category.total_limit = Some(3);
        category.always_requires_revision = !category.always_requires_revision;
        category.repair.push_str(" changed repair");
        let rebuilt = Config::from_catalog(&settings, catalog).unwrap();
        assert_eq!(rebuilt.recognition_fingerprint(), fingerprint);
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
        // Three earlier blocks are below minimum_speech_samples: never judged.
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
            assert_eq!(d[0].probability, (f64::from(count - 1) * 0.25).min(1.0));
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
        let d = c.suppress(&[] as &[Vec<Label>], &expose, &speeches, "b");
        assert_eq!(d.len(), 1);
        assert!(d[0].requires_revision && d[0].probability == 1.0);
        assert!(c.repair(&d).unwrap().contains("香草揭巧克力的短"));
    }
}
