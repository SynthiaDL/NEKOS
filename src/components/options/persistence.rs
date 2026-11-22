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

/// Persist generated options for the exact session boundary and its fork-point lookup key.
pub async fn save_options(
    storage: &Storage,
    boundary: &Boundary,
    stored: &CheckedStoredOptions,
) -> Result<()> {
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
    storage.cache_documents(OPTIONS_NAMESPACE, &entries).await?;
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
pub async fn copy_options_for_fork(
    storage: &Storage,
    parent_session_id: &str,
    fork_head: Option<&str>,
    child_session: &Session,
) -> Result<()> {
    let key = fork_key(
        parent_session_id,
        fork_head,
        &child_session.player_character,
    );
    let Some(doc) = storage
        .cached_documents(OPTIONS_NAMESPACE, &[key])
        .await?
        .into_values()
        .next()
    else {
        return Ok(());
    };
    let stored = decode_stored_options(&doc)?;
    if stored.player_character.trim() != child_session.player_character.trim() {
        return Ok(());
    }
    save_options(storage, &child_session.boundary(), &stored).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::{
        planning::persistence::planning_document, planning::state::PlanningState,
    };
    use nekos_contracts::{Usage, persistence::CommitBatch};

    #[test]
    fn stored_options_check_the_speaker_against_the_stored_player() {
        let options = OptionSet::new(vec![SuggestedOption {
            input: "嘉祥：好。".into(),
            note: None,
        }])
        .check(1, "嘉祥")
        .unwrap();
        assert!(
            CheckedStoredOptions::from_checked("香草".into(), None, "attempt".into(), options)
                .is_err()
        );
    }

    fn sample_stored(
        player: &str,
        hint: Option<&str>,
        attempt: &str,
        line: &str,
    ) -> CheckedStoredOptions {
        StoredOptions::new(StoredOptionsData {
            player_character: player.into(),
            player_hint: hint.map(str::to_owned),
            attempt_id: attempt.into(),
            options: vec![
                SuggestedOption {
                    input: format!("{player}：{line}"),
                    note: Some("说明".into()),
                },
                SuggestedOption {
                    input: "[整理围裙]".into(),
                    note: None,
                },
            ],
        })
        .check()
        .unwrap()
    }

    async fn commit_turn(
        storage: &Storage,
        session: &Session,
        turn_id: &str,
        turn_sequence: u64,
    ) -> Session {
        let mut docs = vec![planning_document(&PlanningState::default()).unwrap()];
        docs.push(
            Document::encode(
                "nekos.narrative",
                2,
                &serde_json::json!({"elapsed_minutes": 1, "narrative": "巧克力：欢迎回来！"}),
            )
            .unwrap(),
        );
        storage
            .commit_batch(CommitBatch {
                expected: session.boundary(),
                turn_id: turn_id.into(),
                request_id: format!("req-{turn_id}"),
                turn_sequence,
                user_input: "嘉祥：我回来了。".into(),
                end_time: format!("2026-09-03T12:0{turn_sequence}:00+09:00"),
                usage: vec![Usage::ZERO],
                attempt_id: format!("att-{turn_id}"),
                documents: docs,
            })
            .await
            .unwrap();
        storage.get_session(&session.id).await.unwrap()
    }

    #[tokio::test]
    async fn save_load_overwrite_and_boundary_isolation() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::open(dir.path().join("options.sqlite3"))
            .await
            .unwrap();
        let session = crate::components::sessions::create_session(
            &storage,
            "2026-09-03T12:00:00+09:00",
            "嘉祥",
        )
        .await
        .unwrap();

        let b0 = session.boundary();
        assert!(load_options(&storage, &b0, "嘉祥").await.unwrap().is_none());

        let first = sample_stored("嘉祥", None, "att-1", "先检查烤箱。");
        save_options(&storage, &b0, &first).await.unwrap();
        assert_eq!(
            load_options(&storage, &b0, "嘉祥").await.unwrap(),
            Some(first)
        );
        assert!(load_options(&storage, &b0, "时雨").await.unwrap().is_none());

        let refreshed = sample_stored("嘉祥", Some("看看红茶"), "att-2", "换一壶大吉岭。");
        save_options(&storage, &b0, &refreshed).await.unwrap();
        assert_eq!(
            load_options(&storage, &b0, "嘉祥").await.unwrap(),
            Some(refreshed.clone())
        );

        // Changing player character increments context_revision and isolates previous options.
        storage
            .set_player_character(&session.id, "时雨")
            .await
            .unwrap();
        let switched = storage.get_session(&session.id).await.unwrap();
        assert_ne!(switched.boundary(), b0);
        assert!(
            load_options(&storage, &switched.boundary(), "时雨")
                .await
                .unwrap()
                .is_none()
        );

        // Advancing turn changes head and isolates previous boundary options.
        storage
            .set_player_character(&session.id, "嘉祥")
            .await
            .unwrap();
        let restored = storage.get_session(&session.id).await.unwrap();
        let advanced = commit_turn(&storage, &restored, "turn-1", 1).await;
        assert!(
            load_options(&storage, &advanced.boundary(), "嘉祥")
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn fork_inherits_matching_options_and_stays_isolated() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::open(dir.path().join("fork.sqlite3"))
            .await
            .unwrap();
        let s0 = crate::components::sessions::create_session(
            &storage,
            "2026-09-03T12:00:00+09:00",
            "嘉祥",
        )
        .await
        .unwrap();

        let opts_t0 = sample_stored("嘉祥", None, "att-0", "第0轮建议。");
        save_options(&storage, &s0.boundary(), &opts_t0)
            .await
            .unwrap();

        let s1 = commit_turn(&storage, &s0, "turn-1", 1).await;
        let opts_t1 = sample_stored("嘉祥", Some("关心香草"), "att-1", "第1轮建议。");
        save_options(&storage, &s1.boundary(), &opts_t1)
            .await
            .unwrap();

        let s2 = commit_turn(&storage, &s1, "turn-2", 2).await;
        let opts_t2 = sample_stored("嘉祥", None, "att-2", "第2轮建议。");
        save_options(&storage, &s2.boundary(), &opts_t2)
            .await
            .unwrap();

        // `:fork --before turn-2` sets child head to turn-1 and inherits opts_t1.
        let child = storage.fork_before(&s2.id, "turn-2").await.unwrap();
        assert_eq!(child.last_turn_id.as_deref(), Some("turn-1"));
        copy_options_for_fork(&storage, &s2.id, child.last_turn_id.as_deref(), &child)
            .await
            .unwrap();
        assert_eq!(
            load_options(&storage, &child.boundary(), "嘉祥")
                .await
                .unwrap(),
            Some(opts_t1.clone())
        );

        // Mutating child options does not affect parent at turn-1 or turn-2.
        let child_new = sample_stored("嘉祥", Some("分支新方向"), "att-child", "分支建议。");
        save_options(&storage, &child.boundary(), &child_new)
            .await
            .unwrap();
        assert_eq!(
            load_options(&storage, &s1.boundary(), "嘉祥")
                .await
                .unwrap(),
            Some(opts_t1)
        );
        assert_eq!(
            load_options(&storage, &s2.boundary(), "嘉祥")
                .await
                .unwrap(),
            Some(opts_t2)
        );

        // Fork at initial boundary (head = None) inherits opts_t0.
        let child_t0 = storage.fork_at(&s2.id, None).await.unwrap();
        copy_options_for_fork(&storage, &s2.id, None, &child_t0)
            .await
            .unwrap();
        assert_eq!(
            load_options(&storage, &child_t0.boundary(), "嘉祥")
                .await
                .unwrap(),
            Some(opts_t0)
        );

        // Switching parent to 时雨 before forking does NOT inherit 嘉祥's options.
        storage.set_player_character(&s2.id, "时雨").await.unwrap();
        let s2_shigure = storage.get_session(&s2.id).await.unwrap();
        let child_shigure = storage
            .fork_at(&s2_shigure.id, s2_shigure.last_turn_id.as_deref())
            .await
            .unwrap();
        copy_options_for_fork(
            &storage,
            &s2_shigure.id,
            child_shigure.last_turn_id.as_deref(),
            &child_shigure,
        )
        .await
        .unwrap();
        assert!(
            load_options(&storage, &child_shigure.boundary(), "时雨")
                .await
                .unwrap()
                .is_none()
        );
    }
}
