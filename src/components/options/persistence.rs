//! Boundary-pinned persistence and fork inheritance for advisory options.
use super::types::{CheckedOptionSet, OptionSet, SuggestedOption};
use crate::components::persistence::{Error, Result};
use nekos_contracts::{
    persistence::{Boundary, Document, Session},
    state::Unchecked,
};
use nekos_storage::Storage;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const OPTIONS_DOCUMENT_KIND: &str = "nekos.options";
pub const OPTIONS_NAMESPACE: &str = "nekos.options";
pub const OPTIONS_DOCUMENT_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct StoredOptionsData {
    pub player_character: String,
    pub player_hint: Option<String>,
    pub attempt_id: String,
    pub options: Vec<SuggestedOption>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoredChecked {
    _private: (),
}

/// Stored advisory options with typestate tracking boundary validation.
///
/// ```compile_fail
/// use nekos::components::options::persistence::CheckedStoredOptions;
/// fn mutate_checked(stored: &mut CheckedStoredOptions) {
///     stored.options.clear();
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredOptions<State = Unchecked> {
    data: StoredOptionsData,
    _state: State,
}

pub type CheckedStoredOptions = StoredOptions<StoredChecked>;

impl<'de> Deserialize<'de> for StoredOptions<Unchecked> {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        Ok(Self::new(StoredOptionsData::deserialize(deserializer)?))
    }
}

impl Serialize for StoredOptions<StoredChecked> {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        self.data.serialize(serializer)
    }
}

impl StoredOptions {
    pub fn new(data: StoredOptionsData) -> Self {
        Self {
            data,
            _state: Unchecked,
        }
    }

    pub fn check(self) -> Result<CheckedStoredOptions> {
        check_stored_metadata(
            &self.data.player_character,
            &self.data.attempt_id,
            self.data.options.len(),
        )?;
        let option_count = self.data.options.len();
        let option_set =
            OptionSet::new(self.data.options).check(option_count, &self.data.player_character)?;
        Ok(StoredOptions {
            data: StoredOptionsData {
                player_character: self.data.player_character,
                player_hint: self.data.player_hint,
                attempt_id: self.data.attempt_id,
                options: option_set.into_options(),
            },
            _state: StoredChecked { _private: () },
        })
    }
}

impl StoredOptions<StoredChecked> {
    /// Resolve a player's one-based selection against this committed set.
    pub fn choice(&self, number: usize) -> Option<&SuggestedOption> {
        self.options.get(number.checked_sub(1)?)
    }

    pub fn from_checked(
        player_character: String,
        player_hint: Option<String>,
        attempt_id: String,
        option_set: CheckedOptionSet,
    ) -> Result<Self> {
        if option_set.player() != player_character.trim() {
            return Err(Error::InvalidStoredDocument(
                "stored player differs from the player used to check options".into(),
            ));
        }
        check_stored_metadata(&player_character, &attempt_id, option_set.options.len())?;
        Ok(Self {
            data: StoredOptionsData {
                player_character,
                player_hint,
                attempt_id,
                options: option_set.into_options(),
            },
            _state: StoredChecked { _private: () },
        })
    }
}

impl std::ops::Deref for StoredOptions<StoredChecked> {
    type Target = StoredOptionsData;
    fn deref(&self) -> &Self::Target {
        &self.data
    }
}

fn check_stored_metadata(
    player_character: &str,
    attempt_id: &str,
    option_count: usize,
) -> Result<()> {
    if player_character.trim().is_empty() {
        return Err(Error::InvalidStoredDocument(
            "stored options player_character must not be empty".into(),
        ));
    }
    if attempt_id.trim().is_empty() {
        return Err(Error::InvalidStoredDocument(
            "stored options attempt_id must not be empty".into(),
        ));
    }
    if option_count == 0 {
        return Err(Error::InvalidStoredDocument(
            "stored options must contain at least one option".into(),
        ));
    }
    Ok(())
}

fn boundary_key(boundary: &Boundary) -> String {
    serde_json::to_string(&(
        "boundary",
        &boundary.session_id,
        &boundary.head,
        boundary.context_revision,
    ))
    .expect("options boundary key is serializable")
}

fn fork_key(session_id: &str, head: Option<&str>, player_character: &str) -> String {
    serde_json::to_string(&("fork", session_id, head, player_character.trim()))
        .expect("options fork key is serializable")
}

fn decode_stored_options(doc: &Document) -> Result<CheckedStoredOptions> {
    if doc.kind() != OPTIONS_DOCUMENT_KIND {
        return Err(Error::InvalidStoredDocument(format!(
            "unexpected options document kind {:?}",
            doc.kind()
        )));
    }
    let stored: StoredOptions = doc.decode(OPTIONS_DOCUMENT_VERSION)?;
    stored.check()
}

fn option_documents(
    boundary: &Boundary,
    stored: &CheckedStoredOptions,
) -> Result<BTreeMap<String, Document>> {
    let doc = Document::encode(OPTIONS_DOCUMENT_KIND, OPTIONS_DOCUMENT_VERSION, stored)?;
    let mut entries = BTreeMap::new();
    entries.insert(boundary_key(boundary), doc.clone());
    entries.insert(
        fork_key(
            &boundary.session_id,
            boundary.head.as_deref(),
            &stored.player_character,
        ),
        doc,
    );
    Ok(entries)
}

/// Publish this attempt's options and complete it at the original boundary atomically.
pub async fn save_options(
    storage: &Storage,
    boundary: &Boundary,
    stored: &CheckedStoredOptions,
) -> Result<()> {
    storage
        .publish_read_only_result(
            boundary.clone(),
            stored.attempt_id.clone(),
            nekos_contracts::persistence::AttemptKind::Options,
            OPTIONS_NAMESPACE.into(),
            option_documents(boundary, stored)?,
        )
        .await?;
    Ok(())
}

/// Load stored options pinned to `boundary`, verifying they belong to `current_player`.
pub async fn load_options(
    storage: &Storage,
    boundary: &Boundary,
    current_player: &str,
) -> Result<Option<CheckedStoredOptions>> {
    let key = boundary_key(boundary);
    let Some(doc) = storage
        .cached_documents(OPTIONS_NAMESPACE, &[key])
        .await?
        .into_values()
        .next()
    else {
        return Ok(None);
    };
    let stored = decode_stored_options(&doc)?;
    if stored.player_character.trim() != current_player.trim() {
        return Ok(None);
    }
    Ok(Some(stored))
}

/// Inherit matching parent options at `fork_head` into `child_session`'s starting boundary.
pub(crate) fn inherit_options(
    child: &Session,
    cache: &nekos_storage::DerivedDocuments<'_>,
) -> Result<()> {
    let origin = child
        .fork_origin
        .as_ref()
        .expect("storage supplied a new fork");
    let key = fork_key(
        &origin.session_id,
        origin.head.as_deref(),
        &child.player_character,
    );
    let Some(doc) = cache.get(OPTIONS_NAMESPACE, &key)? else {
        return Ok(());
    };
    let stored = decode_stored_options(&doc)?;
    if stored.player_character.trim() != child.player_character.trim() {
        return Ok(());
    }
    cache.write(
        OPTIONS_NAMESPACE,
        &option_documents(&child.boundary(), &stored)?,
    )?;
    Ok(())
}

#[cfg(test)]
#[path = "persistence_tests.rs"]
mod tests;
