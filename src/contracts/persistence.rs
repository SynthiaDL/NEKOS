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
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::future::Future;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Session {
    pub id: String,
    pub player_character: String,
    pub scene_id: Option<String>,
    pub parent_session_id: Option<String>,
    pub parent_session_last_turn_id: Option<String>,
    pub last_turn_id: Option<String>,
    pub context_revision: u64,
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GenerationAttempt {
    pub id: String,
    pub session_id: String,
    pub request_id: String,
    pub parent_turn_id: Option<String>,
    pub status: String,
    pub error: Option<String>,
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DocumentData {
    pub kind: String,
    pub version: u32,
    /// None is a tombstone; JSON null remains an ordinary payload.
    pub payload: Option<Value>,
}
#[derive(Debug, Clone, PartialEq)]
pub struct Document<State = DocumentChecked> {
    data: DocumentData,
    state: State,
}
#[derive(Debug, Clone, PartialEq)]
pub struct DocumentChecked;
impl<State> std::ops::Deref for Document<State> {
    type Target = DocumentData;
    fn deref(&self) -> &DocumentData {
        &self.data
    }
}
impl<State> Serialize for Document<State> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        self.data.serialize(s)
    }
}
impl<'de> Deserialize<'de> for Document<super::state::Unchecked> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        DocumentData::deserialize(d).map(Self::new)
    }
}
impl Document<super::state::Unchecked> {
    pub fn new(data: DocumentData) -> Self {
        Self {
            data,
            state: super::state::Unchecked,
        }
    }
    pub fn check(self) -> Result<Document<DocumentChecked>> {
        if self.data.kind.trim().is_empty() || self.data.version == 0 {
            return Err(DocumentError::InvalidStoredDocument(
                "document kind and version must be nonempty".into(),
            ));
        }
        Ok(Document {
            data: self.data,
            state: DocumentChecked,
        })
    }
}
impl Document<DocumentChecked> {
    pub fn encode<T: Serialize>(kind: impl Into<String>, version: u32, value: &T) -> Result<Self> {
        Document::new(DocumentData {
            kind: kind.into(),
            version,
            payload: Some(serde_json::to_value(value)?),
        })
        .check()
    }
    pub fn decode<T: serde::de::DeserializeOwned>(&self, version: u32) -> Result<T> {
        if self.version != version {
            return Err(DocumentError::InvalidStoredDocument(format!(
                "{}: unsupported version {} (expected {version})",
                self.kind, self.version
            )));
        }
        let value = self.payload.clone().ok_or_else(|| {
            DocumentError::InvalidStoredDocument(format!("{} is deleted", self.kind))
        })?;
        Ok(serde_json::from_value(value)?)
    }
    pub fn deleted(kind: impl Into<String>) -> Result<Self> {
        Document::new(DocumentData {
            kind: kind.into(),
            version: 1,
            payload: None,
        })
        .check()
    }
    pub fn into_data(self) -> DocumentData {
        self.data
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
    pub character_canon: String,
    pub current_time: String,
    pub context: String,
}
