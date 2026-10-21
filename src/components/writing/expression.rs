//! Independent expression draws. A draw never allocates an appearance or a persona facet.
use crate::components::error::Error;
use crate::components::error::Result;
use std::collections::{BTreeMap, BTreeSet};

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
#[serde(try_from = "SharedCatalogFile")]
pub struct SharedCatalog {
    characters: Vec<String>,
    fallback: Style,
    styles: Vec<Style>,
}

#[derive(Debug, Deserialize)]
#[serde(try_from = "CharacterCatalogFile")]
pub struct CharacterCatalog {
    character: String,
    fallback: Option<Style>,
    styles: Vec<Style>,
    /// Absent means all shared styles; an empty list means none.
    allowed_shared_styles: Option<Vec<String>>,
    base_voice: Option<String>,
}

#[derive(Deserialize)]
struct SharedCatalogFile {
    characters: Vec<String>,
    fallback: Style,
    styles: Vec<Style>,
    #[serde(flatten)]
    metadata: BTreeMap<String, serde_json::Value>,
}
impl TryFrom<SharedCatalogFile> for SharedCatalog {
    type Error = &'static str;
    fn try_from(file: SharedCatalogFile) -> std::result::Result<Self, Self::Error> {
        if ["character", "allowed_shared_styles", "base_voice"]
            .iter()
            .any(|key| file.metadata.contains_key(*key))
        {
            return Err("shared catalog cannot contain character catalog fields");
        }
        Ok(Self {
            characters: file.characters,
            fallback: file.fallback,
            styles: file.styles,
        })
    }
}
#[derive(Deserialize)]
struct CharacterCatalogFile {
    character: String,
    fallback: Option<Style>,
    styles: Vec<Style>,
    allowed_shared_styles: Option<Vec<String>>,
    base_voice: Option<String>,
    #[serde(flatten)]
    metadata: BTreeMap<String, serde_json::Value>,
}
impl TryFrom<CharacterCatalogFile> for CharacterCatalog {
    type Error = &'static str;
    fn try_from(file: CharacterCatalogFile) -> std::result::Result<Self, Self::Error> {
        if file.metadata.contains_key("characters") {
            return Err("character catalog cannot contain shared characters");
        }
        Ok(Self {
            character: file.character,
            fallback: file.fallback,
            styles: file.styles,
            allowed_shared_styles: file.allowed_shared_styles,
            base_voice: file.base_voice,
        })
    }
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

fn validate_catalog(fallback: Option<&Style>, styles: &[Style]) -> Result<()> {
    let mut ids = BTreeSet::new();
    for style in fallback.into_iter().chain(styles) {
        if style.id.trim().is_empty()
            || style.name.trim().is_empty()
            || style.instruction.trim().is_empty()
            || !ids.insert(&style.id)
        {
            return Err(invalid(format!("{}: empty or duplicate style", "catalog")));
        }
    }
    if fallback.is_some_and(|s| s.id != "natural") || styles.iter().any(|s| s.id == "natural") {
        return Err(invalid("natural must be the fallback, not a style"));
    }
    Ok(())
}

impl ExpressionConfig {
    pub fn from_catalogs(shared: SharedCatalog, characters: Vec<CharacterCatalog>) -> Result<Self> {
        validate_catalog(Some(&shared.fallback), &shared.styles)?;
        let natural = shared.fallback;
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
        for catalog in characters {
            validate_catalog(catalog.fallback.as_ref(), &catalog.styles)?;
            let actor = catalog.character;
            if actor.trim().is_empty() {
                return Err(invalid("character catalog requires a nonempty character"));
            }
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
    use std::path::Path;

    fn configured() -> ExpressionConfig {
        crate::components::writing::config::expression::load_expression(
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
    fn shared_and_character_catalogs_have_distinct_contracts() {
        let shared = include_str!("../../../prompts/nekomimi-expression-styles.json");
        let character = include_str!("../../../prompts/vanilla-expression-styles.json");
        assert!(serde_json::from_str::<SharedCatalog>(shared).is_ok());
        assert!(serde_json::from_str::<CharacterCatalog>(character).is_ok());
        assert!(serde_json::from_str::<SharedCatalog>(character).is_err());
        assert!(serde_json::from_str::<CharacterCatalog>(shared).is_err());
        let mut missing_fallback: serde_json::Value = serde_json::from_str(shared).unwrap();
        let mut mixed_shared = missing_fallback.clone();
        mixed_shared["character"] = serde_json::json!("香草");
        assert!(serde_json::from_value::<SharedCatalog>(mixed_shared).is_err());
        let mut mixed_character: serde_json::Value = serde_json::from_str(character).unwrap();
        mixed_character["characters"] = serde_json::json!(["香草"]);
        assert!(serde_json::from_value::<CharacterCatalog>(mixed_character).is_err());
        missing_fallback.as_object_mut().unwrap().remove("fallback");
        assert!(serde_json::from_value::<SharedCatalog>(missing_fallback).is_err());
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
                crate::components::writing::config::expression::load_expression(
                    Path::new("prompts/nekomimi-expression-styles.json"),
                    std::slice::from_ref(&character)
                )
                .is_err()
            );
        }
    }
}
