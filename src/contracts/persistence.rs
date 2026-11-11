//! Commit metadata and versioned documents. Business payloads are opaque to storage.
use crate::contracts::Usage;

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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForkOrigin {
    pub session_id: String,
    pub head: Option<String>,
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
        let fork_origin = match (w.parent_session_id, w.parent_session_last_turn_id) {
            (Some(session_id), head) => Some(ForkOrigin { session_id, head }),
            (None, None) => None,
            (None, Some(_)) => {
                return Err(DocumentError::InvalidStoredDocument(
                    "fork head requires parent session".into(),
                ));
            }
        };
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
        let mut state = serializer.serialize_struct("SessionWire", 7)?;
        state.serialize_field("id", &self.id)?;
        state.serialize_field("player_character", &self.player_character)?;
        state.serialize_field("scene_id", &self.scene_id)?;
        state.serialize_field(
            "parent_session_id",
            &self.fork_origin.as_ref().map(|f| &f.session_id),
        )?;
        state.serialize_field(
            "parent_session_last_turn_id",
            &self.fork_origin.as_ref().and_then(|f| f.head.as_ref()),
        )?;
        state.serialize_field("last_turn_id", &self.last_turn_id)?;
        state.serialize_field("context_revision", &self.context_revision)?;
        state.end()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Scene {
    pub id: String,
    pub title: String,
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

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(try_from = "AttemptWire")]
pub struct GenerationAttempt {
    pub id: String,
    pub session_id: String,
    pub request_id: String,
    pub parent_turn_id: Option<String>,
    pub status: AttemptStatus,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttemptStatus {
    Running,
    Completed,
    Duplicate,
    Failed { error: String },
}
impl AttemptStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Duplicate => "duplicate",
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
    status: String,
    error: Option<String>,
}
impl TryFrom<AttemptWire> for GenerationAttempt {
    type Error = DocumentError;
    fn try_from(w: AttemptWire) -> Result<Self> {
        Ok(Self {
            id: w.id,
            session_id: w.session_id,
            request_id: w.request_id,
            parent_turn_id: w.parent_turn_id,
            status: AttemptStatus::decode(&w.status, w.error)?,
        })
    }
}
impl Serialize for GenerationAttempt {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        let mut state = serializer.serialize_struct("AttemptWire", 6)?;
        state.serialize_field("id", &self.id)?;
        state.serialize_field("session_id", &self.session_id)?;
        state.serialize_field("request_id", &self.request_id)?;
        state.serialize_field("parent_turn_id", &self.parent_turn_id)?;
        state.serialize_field("status", self.status.as_str())?;
        state.serialize_field("error", &self.status.error())?;
        state.end()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GenerationStage {
    pub attempt_id: String,
    pub stage_index: u32,
    pub stage: String,
    #[serde(rename = "provider")]
    pub backend: String,
    pub model: String,
    pub output: String,
    pub usage: Usage,
    pub duration_ms: u64,
    pub request_attempts: u32,
    pub retry_wait_ms: u64,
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
/// use nekos::contracts::persistence::Document;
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
    pub current_time: String,
    pub context: String,
}

#[cfg(test)]
mod choice_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn document_wire_check_and_consumption_preserve_payloads() {
        use crate::contracts::state::Unchecked;
        let wire = json!({"kind": "example", "version": 2, "payload": {"value": 7}});
        let checked = serde_json::from_value::<Document<Unchecked>>(wire.clone())
            .unwrap()
            .check()
            .unwrap();
        assert_eq!(serde_json::to_value(&checked).unwrap(), wire);
        assert_eq!(checked.decode::<Value>(2).unwrap(), json!({"value": 7}));
        assert_eq!(
            checked.into_parts(),
            ("example".into(), 2, Some(json!({"value": 7})))
        );
        assert!(Document::new(String::new(), 1, None).check().is_err());
        assert!(Document::new("example".into(), 0, None).check().is_err());
        let null = Document::new("example".into(), 1, Some(Value::Null))
            .check()
            .unwrap();
        assert_eq!(null.decode::<Value>(1).unwrap(), Value::Null);
        let deleted = Document::deleted("example").unwrap();
        assert!(deleted.payload().is_none());
        assert!(deleted.decode::<Value>(1).is_err());
    }

    #[test]
    fn attempt_wire_rejects_inconsistent_status_and_preserves_valid_shape() {
        let wire = json!({"id":"a","session_id":"s","request_id":"r","parent_turn_id":null,"status":"failed","error":"failure"});
        let attempt: GenerationAttempt = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(
            attempt.status,
            AttemptStatus::Failed {
                error: "failure".into()
            }
        );
        assert_eq!(serde_json::to_value(attempt).unwrap(), wire);
        for (status, error) in [
            ("running", json!("failure")),
            ("completed", json!("failure")),
            ("duplicate", json!("failure")),
            ("failed", json!(null)),
            ("unknown", json!(null)),
        ] {
            let mut invalid = wire.clone();
            invalid["status"] = json!(status);
            invalid["error"] = error;
            assert!(serde_json::from_value::<GenerationAttempt>(invalid).is_err());
        }
    }

    #[test]
    fn session_wire_supports_empty_fork_and_rejects_orphan_head() {
        let wire = json!({"id":"s","player_character":"p","scene_id":null,"parent_session_id":"parent","parent_session_last_turn_id":null,"last_turn_id":null,"context_revision":0});
        let session: Session = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(
            session.fork_origin,
            Some(ForkOrigin {
                session_id: "parent".into(),
                head: None
            })
        );
        assert_eq!(serde_json::to_value(session).unwrap(), wire);
        let mut invalid = wire;
        invalid["parent_session_id"] = json!(null);
        invalid["parent_session_last_turn_id"] = json!("turn");
        assert!(serde_json::from_value::<Session>(invalid).is_err());
    }
}
