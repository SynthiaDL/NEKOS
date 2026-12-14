//! Commit metadata and versioned documents. Business payloads are opaque to storage.
use crate::Usage;

#[derive(Debug, thiserror::Error)]
pub enum DocumentError {
    #[error("invalid stored document: {0}")]
    InvalidStoredDocument(String),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
}
type Result<T> = std::result::Result<T, DocumentError>;
use serde::{Deserialize, Serialize, ser::SerializeStruct};
use serde_json::Value;
use std::future::Future;

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(try_from = "SessionWire")]
pub struct Session {
    pub id: String,
    pub player_character: String,
    pub scene_id: Option<String>,
    pub fork_origin: Option<ForkOrigin>,
    pub last_turn_id: Option<String>,
    pub context_revision: u64,
}

impl Session {
    pub fn boundary(&self) -> Boundary {
        Boundary::from(self)
    }

    pub fn branch_sampling_key(&self, root_session_id: &str) -> String {
        format!(
            "{root_session_id}:{}",
            self.last_turn_id.as_deref().unwrap_or("initial")
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForkOrigin {
    pub session_id: String,
    pub head: Option<String>,
}
impl ForkOrigin {
    pub fn encode(origin: Option<&Self>) -> (Option<&str>, Option<&str>) {
        (
            origin.map(|f| f.session_id.as_str()),
            origin.and_then(|f| f.head.as_deref()),
        )
    }

    pub fn decode(
        parent_session_id: Option<String>,
        parent_session_last_turn_id: Option<String>,
    ) -> Result<Option<Self>> {
        match (parent_session_id, parent_session_last_turn_id) {
            (Some(session_id), head) => Ok(Some(Self { session_id, head })),
            (None, None) => Ok(None),
            (None, Some(_)) => Err(DocumentError::InvalidStoredDocument(
                "fork head requires parent session".into(),
            )),
        }
    }
}
#[derive(Serialize, Deserialize)]
struct SessionWire {
    id: String,
    player_character: String,
    scene_id: Option<String>,
    parent_session_id: Option<String>,
    parent_session_last_turn_id: Option<String>,
    last_turn_id: Option<String>,
    context_revision: u64,
}
impl TryFrom<SessionWire> for Session {
    type Error = DocumentError;
    fn try_from(w: SessionWire) -> Result<Self> {
        let fork_origin = ForkOrigin::decode(w.parent_session_id, w.parent_session_last_turn_id)?;
        Ok(Self {
            id: w.id,
            player_character: w.player_character,
            scene_id: w.scene_id,
            fork_origin,
            last_turn_id: w.last_turn_id,
            context_revision: w.context_revision,
        })
    }
}
impl Serialize for Session {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        let (parent_session_id, parent_session_last_turn_id) =
            ForkOrigin::encode(self.fork_origin.as_ref());
        let mut state = serializer.serialize_struct("SessionWire", 7)?;
        state.serialize_field("id", &self.id)?;
        state.serialize_field("player_character", &self.player_character)?;
        state.serialize_field("scene_id", &self.scene_id)?;
        state.serialize_field("parent_session_id", &parent_session_id)?;
        state.serialize_field("parent_session_last_turn_id", &parent_session_last_turn_id)?;
        state.serialize_field("last_turn_id", &self.last_turn_id)?;
        state.serialize_field("context_revision", &self.context_revision)?;
        state.end()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionScene {
    pub id: String,
    pub title: String,
    pub context: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ArchivedTurn {
    pub id: String,
    pub session_id: String,
    pub parent_turn_id: Option<String>,
    pub request_id: String,
    pub turn_sequence: u64,
    pub user_input: String,
    pub end_time: String,
}
impl ArchivedTurn {
    pub fn turn_number(&self) -> Result<usize> {
        usize::try_from(self.turn_sequence).map_err(|_| {
            DocumentError::InvalidStoredDocument(
                "turn sequence exceeds platform index range".into(),
            )
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GenerationAttemptData {
    pub id: String,
    pub session_id: String,
    pub request_id: String,
    pub parent_turn_id: Option<String>,
    pub kind: AttemptKind,
    pub status: AttemptStatus,
    pub linked_turn_id: Option<String>,
    pub created_at: i64,
    pub finished_at: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AttemptChecked {
    _private: (),
}

/// Persisted generation attempt with typestate tracking kind/status/link invariant validation.
///
/// ```compile_fail
/// use nekos_contracts::persistence::CheckedGenerationAttempt;
/// fn mutate_checked(attempt: &mut CheckedGenerationAttempt) {
///     attempt.id.clear();
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GenerationAttempt<State = crate::state::Unchecked> {
    data: GenerationAttemptData,
    _state: State,
}

pub type CheckedGenerationAttempt = GenerationAttempt<AttemptChecked>;

impl GenerationAttempt {
    pub fn new(data: GenerationAttemptData) -> Self {
        Self {
            data,
            _state: crate::state::Unchecked,
        }
    }

    pub fn check(self) -> Result<CheckedGenerationAttempt> {
        self.data
            .kind
            .validate(&self.data.status, self.data.linked_turn_id.as_deref())?;
        Ok(GenerationAttempt {
            data: self.data,
            _state: AttemptChecked { _private: () },
        })
    }
}

impl GenerationAttempt<AttemptChecked> {
    /// Construct a valid running attempt without a linked turn.
    pub fn running(
        id: String,
        session_id: String,
        request_id: String,
        parent_turn_id: Option<String>,
        kind: AttemptKind,
    ) -> Self {
        Self {
            data: GenerationAttemptData {
                id,
                session_id,
                request_id,
                parent_turn_id,
                kind,
                status: AttemptStatus::Running,
                linked_turn_id: None,
                created_at: 0,
                finished_at: None,
            },
            _state: AttemptChecked { _private: () },
        }
    }

    pub fn into_parts(self) -> GenerationAttemptData {
        self.data
    }
}

impl std::ops::Deref for GenerationAttempt<AttemptChecked> {
    type Target = GenerationAttemptData;
    fn deref(&self) -> &Self::Target {
        &self.data
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AttemptKind {
    Turn,
    Options,
    Prewarm,
}
impl AttemptKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Turn => "turn",
            Self::Options => "options",
            Self::Prewarm => "prewarm",
        }
    }
    pub fn decode(kind: &str) -> Result<Self> {
        match kind {
            "turn" => Ok(Self::Turn),
            "options" => Ok(Self::Options),
            "prewarm" => Ok(Self::Prewarm),
            _ => Err(DocumentError::InvalidStoredDocument(format!(
                "invalid generation attempt kind: {kind}"
            ))),
        }
    }
    fn validate(self, status: &AttemptStatus, linked_turn_id: Option<&str>) -> Result<()> {
        match (self, status, linked_turn_id) {
            (
                Self::Turn,
                AttemptStatus::Running | AttemptStatus::Cancelled | AttemptStatus::Failed { .. },
                None,
            )
            | (
                Self::Options | Self::Prewarm,
                AttemptStatus::Running
                | AttemptStatus::Completed
                | AttemptStatus::Cancelled
                | AttemptStatus::Failed { .. },
                None,
            ) => Ok(()),
            (
                Self::Turn,
                AttemptStatus::Running | AttemptStatus::Cancelled | AttemptStatus::Failed { .. },
                Some(_),
            ) => Err(DocumentError::InvalidStoredDocument(format!(
                "turn generation attempt with status {} cannot link a committed turn",
                status.as_str()
            ))),
            (Self::Turn, AttemptStatus::Completed | AttemptStatus::Duplicate, Some(id))
                if !id.trim().is_empty() =>
            {
                Ok(())
            }
            (Self::Turn, AttemptStatus::Completed | AttemptStatus::Duplicate, _) => {
                Err(DocumentError::InvalidStoredDocument(format!(
                    "turn generation attempt with status {} requires a nonempty linked_turn_id",
                    status.as_str()
                )))
            }
            (Self::Options | Self::Prewarm, AttemptStatus::Duplicate, _) => {
                Err(DocumentError::InvalidStoredDocument(format!(
                    "{} generation attempt cannot have status duplicate",
                    self.as_str()
                )))
            }
            (
                Self::Options | Self::Prewarm,
                AttemptStatus::Running
                | AttemptStatus::Completed
                | AttemptStatus::Cancelled
                | AttemptStatus::Failed { .. },
                Some(_),
            ) => Err(DocumentError::InvalidStoredDocument(format!(
                "{} generation attempt with status {} cannot link a committed turn",
                self.as_str(),
                status.as_str()
            ))),
        }
    }
}
impl std::fmt::Display for AttemptKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}
impl std::str::FromStr for AttemptKind {
    type Err = DocumentError;
    fn from_str(s: &str) -> Result<Self> {
        Self::decode(s)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttemptStatus {
    Running,
    Completed,
    Duplicate,
    Cancelled,
    Failed { error: String },
}
impl AttemptStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Duplicate => "duplicate",
            Self::Cancelled => "cancelled",
            Self::Failed { .. } => "failed",
        }
    }
    pub fn error(&self) -> Option<&str> {
        match self {
            Self::Failed { error } => Some(error),
            _ => None,
        }
    }
    pub fn decode(status: &str, error: Option<String>) -> Result<Self> {
        match (status, error) {
            ("running", None) => Ok(Self::Running),
            ("completed", None) => Ok(Self::Completed),
            ("duplicate", None) => Ok(Self::Duplicate),
            ("cancelled", None) => Ok(Self::Cancelled),
            ("failed", Some(error)) => Ok(Self::Failed { error }),
            _ => Err(DocumentError::InvalidStoredDocument(format!(
                "invalid generation attempt status/error combination: {status}"
            ))),
        }
    }
}
impl std::fmt::Display for AttemptStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}
#[derive(Serialize, Deserialize)]
struct AttemptWire {
    id: String,
    session_id: String,
    request_id: String,
    parent_turn_id: Option<String>,
    kind: String,
    status: String,
    error: Option<String>,
    linked_turn_id: Option<String>,
    created_at: i64,
    finished_at: Option<i64>,
}
impl<'de> Deserialize<'de> for GenerationAttempt<crate::state::Unchecked> {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let w = AttemptWire::deserialize(deserializer)?;
        let kind = AttemptKind::decode(&w.kind).map_err(serde::de::Error::custom)?;
        let status = AttemptStatus::decode(&w.status, w.error).map_err(serde::de::Error::custom)?;
        Ok(Self::new(GenerationAttemptData {
            id: w.id,
            session_id: w.session_id,
            request_id: w.request_id,
            parent_turn_id: w.parent_turn_id,
            kind,
            status,
            linked_turn_id: w.linked_turn_id,
            created_at: w.created_at,
            finished_at: w.finished_at,
        }))
    }
}
impl Serialize for GenerationAttempt<AttemptChecked> {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        let mut state = serializer.serialize_struct("AttemptWire", 10)?;
        state.serialize_field("id", &self.data.id)?;
        state.serialize_field("session_id", &self.data.session_id)?;
        state.serialize_field("request_id", &self.data.request_id)?;
        state.serialize_field("parent_turn_id", &self.data.parent_turn_id)?;
        state.serialize_field("kind", self.data.kind.as_str())?;
        state.serialize_field("status", self.data.status.as_str())?;
        state.serialize_field("error", &self.data.status.error())?;
        state.serialize_field("linked_turn_id", &self.data.linked_turn_id)?;
        state.serialize_field("created_at", &self.data.created_at)?;
        state.serialize_field("finished_at", &self.data.finished_at)?;
        state.end()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GenerationStage {
    pub attempt_id: String,
    pub stage_index: u32,
    pub stage: String,
    pub backend: String,
    pub model: String,
    pub input: Option<String>,
    pub output: String,
    pub usage: Usage,
    pub duration_ms: u64,
    pub request_attempts: u32,
    pub retry_wait_ms: u64,
    pub cli_version: Option<String>,
    pub instructions_bytes: Option<u64>,
    pub session_reused: Option<bool>,
    /// Backend cache strategy used for this stage, when measured on an LLM backend.
    pub cache_strategy: Option<crate::backend::CacheStrategyKind>,
    /// Runtime prefix/base key for shared prefix synchronization or cache diagnostics.
    pub prefix_cache_key: Option<String>,
    /// Whether this stage triggered history compaction onto a new anchor/lane.
    pub compacted: Option<bool>,
    pub physical_input_tokens: Option<u64>,
    pub context_window: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Boundary {
    pub session_id: String,
    pub head: Option<String>,
    pub context_revision: u64,
}
impl From<&Session> for Boundary {
    fn from(s: &Session) -> Self {
        Self {
            session_id: s.id.clone(),
            head: s.last_turn_id.clone(),
            context_revision: s.context_revision,
        }
    }
}

/// Checked documents expose payloads only after their kind and version are validated.
///
/// ```compile_fail
/// use nekos_contracts::persistence::Document;
/// let doc = Document::new(String::from("kind"), 1, None);
/// doc.payload();
/// ```
#[derive(Debug, Clone, Serialize, PartialEq, accessory::Accessors)]
#[access(get, bounds(State: CheckedDocumentState))]
pub struct Document<State = DocumentChecked> {
    kind: String,
    version: u32,
    /// None is a tombstone; JSON null remains an ordinary payload.
    payload: Option<Value>,
    #[serde(skip)]
    #[access(skip)]
    state: State,
}
#[derive(Debug, Clone, PartialEq)]
pub struct DocumentChecked;
mod document_state {
    pub trait Sealed {}
    impl Sealed for super::DocumentChecked {}
}
pub trait CheckedDocumentState: document_state::Sealed {}
impl CheckedDocumentState for DocumentChecked {}
impl<'de> Deserialize<'de> for Document<super::state::Unchecked> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Wire {
            kind: String,
            version: u32,
            payload: Option<Value>,
        }
        let w = Wire::deserialize(d)?;
        Ok(Self::new(w.kind, w.version, w.payload))
    }
}
impl Document<super::state::Unchecked> {
    pub fn new(kind: String, version: u32, payload: Option<Value>) -> Self {
        Self {
            kind,
            version,
            payload,
            state: super::state::Unchecked,
        }
    }
    pub fn check(self) -> Result<Document<DocumentChecked>> {
        if self.kind.trim().is_empty() || self.version == 0 {
            return Err(DocumentError::InvalidStoredDocument(
                "document kind and version must be nonempty".into(),
            ));
        }
        Ok(Document {
            kind: self.kind,
            version: self.version,
            payload: self.payload,
            state: DocumentChecked,
        })
    }
}
impl Document<DocumentChecked> {
    pub fn encode<T: Serialize>(kind: impl Into<String>, version: u32, value: &T) -> Result<Self> {
        Document::new(kind.into(), version, Some(serde_json::to_value(value)?)).check()
    }
    pub fn decode<T: serde::de::DeserializeOwned>(&self, version: u32) -> Result<T> {
        if self.version != version {
            return Err(DocumentError::InvalidStoredDocument(format!(
                "{}: unsupported version {} (expected {version})",
                self.kind, self.version
            )));
        }
        let value = self.payload.as_ref().ok_or_else(|| {
            DocumentError::InvalidStoredDocument(format!("{} is deleted", self.kind))
        })?;
        Ok(T::deserialize(value)?)
    }
    pub fn deleted(kind: impl Into<String>) -> Result<Self> {
        Document::new(kind.into(), 1, None).check()
    }
    pub fn into_parts(self) -> (String, u32, Option<Value>) {
        (self.kind, self.version, self.payload)
    }
}

#[derive(Debug, Clone)]
pub struct CommitBatch {
    pub expected: Boundary,
    pub turn_id: String,
    pub request_id: String,
    pub turn_sequence: u64,
    pub user_input: String,
    pub end_time: String,
    pub usage: Vec<Usage>,
    pub attempt_id: String,
    pub documents: Vec<Document>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitReceipt {
    pub turn: ArchivedTurn,
    pub inserted: bool,
}

/// Small port used by workflows and new business components; no business result types.
pub trait CommitStore: Send + Sync {
    type Error: std::error::Error + Send + Sync + 'static;
    fn document_at(
        &self,
        boundary: &Boundary,
        kind: &str,
    ) -> impl Future<Output = std::result::Result<Option<Document>, Self::Error>> + Send;
    fn commit_batch(
        &self,
        batch: CommitBatch,
    ) -> impl Future<Output = std::result::Result<CommitReceipt, Self::Error>> + Send;
}

#[derive(Debug, Clone)]
pub struct SceneRecord {
    pub id: String,
    pub title: String,
    pub initial_time: String,
    pub context: String,
}

#[cfg(test)]
#[path = "persistence_tests.rs"]
mod choice_tests;
