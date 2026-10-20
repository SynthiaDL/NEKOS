//! Independent expression draws. A draw never allocates an appearance or a persona facet.
use crate::domain::{Error, Result};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use rand::{Rng, SeedableRng, rngs::StdRng};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct Style {
    pub id: String,
    pub name: String,
    pub instruction: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub constraints: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suitable_when: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Catalog {
    #[serde(default)]
    characters: Vec<String>,
    character: Option<String>,
    fallback: Option<Style>,
    styles: Vec<Style>,
    /// Absent means all shared styles; an empty list means none.
    allowed_shared_styles: Option<Vec<String>>,
    base_voice: Option<String>,
}

#[derive(Debug, Clone)]
struct Pool {
    natural: Style,
    styles: Vec<Style>,
    base_voice: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ExpressionConfig {
    pools: BTreeMap<String, Pool>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Draw {
    pub actor: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_voice: Option<String>,
    pub style: Style,
}

fn invalid(message: impl std::fmt::Display) -> Error {
    Error::InvalidConfiguration(format!("expression styles: {message}"))
}

fn read_catalog(path: &Path) -> Result<Catalog> {
    let source = std::fs::read_to_string(path)
        .map_err(|error| invalid(format!("cannot read {}: {error}", path.display())))?;
    let catalog: Catalog = serde_json::from_str(&source)
        .map_err(|error| invalid(format!("{}: {error}", path.display())))?;
    let mut ids = BTreeSet::new();
    for style in catalog.fallback.iter().chain(&catalog.styles) {
        if style.id.trim().is_empty()
            || style.name.trim().is_empty()
            || style.instruction.trim().is_empty()
            || !ids.insert(&style.id)
        {
            return Err(invalid(format!(
                "{}: empty or duplicate style",
                path.display()
            )));
        }
    }
    if catalog.fallback.as_ref().is_some_and(|s| s.id != "natural")
        || catalog.styles.iter().any(|s| s.id == "natural")
    {
        return Err(invalid("natural must be the fallback, not a style"));
    }
    Ok(catalog)
}

impl ExpressionConfig {
    pub fn load(shared_path: &Path, character_paths: &[std::path::PathBuf]) -> Result<Self> {
        let shared = read_catalog(shared_path)?;
        let natural = shared
            .fallback
            .ok_or_else(|| invalid("shared catalog requires natural fallback"))?;
        let mut pools = BTreeMap::new();
        for actor in &shared.characters {
            if actor.trim().is_empty() || pools.contains_key(actor) {
                return Err(invalid("shared characters must be unique and nonempty"));
            }
            pools.insert(
                actor.clone(),
                Pool {
                    natural: natural.clone(),
                    styles: shared.styles.clone(),
                    base_voice: None,
                },
            );
        }
        let mut overridden = BTreeSet::new();
        for path in character_paths {
            let catalog = read_catalog(path)?;
            let actor = catalog
                .character
                .filter(|a| !a.trim().is_empty())
                .ok_or_else(|| invalid(format!("{}: character is required", path.display())))?;
            if !overridden.insert(actor.clone()) {
                return Err(invalid(format!("duplicate character catalog: {actor}")));
            }
            let mut styles = match catalog.allowed_shared_styles {
                None => shared.styles.clone(),
                Some(ids) => {
                    let mut seen = BTreeSet::new();
                    let mut selected = Vec::new();
                    for id in ids {
                        if !seen.insert(id.clone()) {
                            return Err(invalid(format!("duplicate shared style: {id}")));
                        }
                        selected.push(
                            shared
                                .styles
                                .iter()
                                .find(|s| s.id == id)
                                .ok_or_else(|| invalid(format!("unknown shared style: {id}")))?
                                .clone(),
                        );
                    }
                    selected
                }
            };
            for style in catalog.styles {
                if styles.iter().any(|s| s.id == style.id) {
                    return Err(invalid(format!(
                        "{actor}: conflicting style id {}",
                        style.id
                    )));
                }
                styles.push(style);
            }
            pools.insert(
                actor,
                Pool {
                    natural: catalog.fallback.unwrap_or_else(|| natural.clone()),
                    styles,
                    base_voice: catalog.base_voice,
                },
            );
        }
        if pools.is_empty() {
            return Err(invalid("no characters configured"));
        }
        Ok(Self { pools })
    }

    pub fn validate_actors(&self, actors: &[String]) -> Result<()> {
        for actor in self.pools.keys() {
            if !actors.contains(actor) {
                return Err(invalid(format!("unknown NPC: {actor}")));
            }
        }
        Ok(())
    }

    /// Each actor gets an equal-weight choice from natural + shared + dedicated styles.
    /// Seeds are separate from drama RNG and other actors, stable across retries/forks.
    pub fn draw(&self, boundary: &str, player: &str) -> Vec<Draw> {
        self.pools
            .iter()
            .filter(|(actor, _)| actor.as_str() != player)
            .map(|(actor, pool)| {
                let seed: [u8; 32] =
                    Sha256::digest(format!("expression-v1:{boundary}:{actor}")).into();
                let index = StdRng::from_seed(seed).random_range(0..=pool.styles.len());
                Draw {
                    actor: actor.clone(),
                    base_voice: pool.base_voice.clone(),
                    style: if index == 0 {
                        pool.natural.clone()
                    } else {
                        pool.styles[index - 1].clone()
                    },
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn configured() -> ExpressionConfig {
        ExpressionConfig::load(
            Path::new("prompts/nekomimi-expression-styles.json"),
            &["chocola", "vanilla", "azuki", "fraise"].map(|name| {
                std::path::PathBuf::from(format!("prompts/{name}-expression-styles.json"))
            }),
        )
        .unwrap()
    }

    #[test]
    fn configured_pools_respect_canon_scope_and_keep_natural() {
        let config = configured();
        let ids = |actor: &str| {
            config.pools[actor]
                .styles
                .iter()
                .map(|s| s.id.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(ids("草莓"), ["direct", "repeat"]);
        for actor in ["椰子", "枫", "桂", "红豆"] {
            assert_eq!(ids(actor), ["direct", "repeat", "exaggerated_scale"]);
        }
        assert_eq!(
            ids("香草"),
            [
                "direct",
                "repeat",
                "exaggerated_scale",
                "deadpan",
                "solemn",
                "sound"
            ]
        );
        assert_eq!(
            ids("巧克力"),
            [
                "direct",
                "repeat",
                "exaggerated_scale",
                "sing",
                "sound",
                "solemn",
                "analogy"
            ]
        );
        assert!(!config.pools.contains_key("水无月时雨"));
        for pool in config.pools.values() {
            assert_eq!(pool.natural.id, "natural");
        }
    }

    #[test]
    fn draws_are_replayable_independent_and_exclude_player() {
        let config = configured();
        let original = config.draw("root:boundary", "嘉祥");
        assert_eq!(original, config.draw("root:boundary", "嘉祥"));
        let mut reduced = config.clone();
        reduced.pools.remove("巧克力");
        assert_eq!(
            reduced.draw("root:boundary", "嘉祥"),
            original
                .iter()
                .filter(|d| d.actor != "巧克力")
                .cloned()
                .collect::<Vec<_>>()
        );
        assert_eq!(
            config.draw("root:boundary", "草莓"),
            original
                .iter()
                .filter(|d| d.actor != "草莓")
                .cloned()
                .collect::<Vec<_>>()
        );
        let mut seen: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for boundary in 0..256 {
            for draw in config.draw(&format!("root:{boundary}"), "嘉祥") {
                seen.entry(draw.actor).or_default().insert(draw.style.id);
            }
        }
        for (actor, pool) in &config.pools {
            let expected = std::iter::once("natural".to_owned())
                .chain(pool.styles.iter().map(|s| s.id.clone()))
                .collect::<BTreeSet<_>>();
            assert_eq!(seen[actor], expected);
        }
    }

    #[test]
    fn malformed_catalog_is_rejected_before_generation() {
        let directory = tempfile::tempdir().unwrap();
        let character = directory.path().join("character.json");
        for source in [
            r#"{"character":"草莓","allowed_shared_styles":["missing"],"styles":[]}"#,
            r#"{"character":"草莓","allowed_shared_styles":["direct","direct"],"styles":[]}"#,
            r#"{"character":"草莓","styles":[{"id":"direct","name":"冲突","instruction":"冲突"}]}"#,
        ] {
            std::fs::write(&character, source).unwrap();
            assert!(
                ExpressionConfig::load(
                    Path::new("prompts/nekomimi-expression-styles.json"),
                    std::slice::from_ref(&character)
                )
                .is_err()
            );
        }
    }
}
