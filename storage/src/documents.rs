//! Versioned document storage scoped to an immutable point on a branch.
use super::Storage;
use crate::{Error, Result};
use nekos_contracts::persistence::{Boundary, Document};
use std::collections::{BTreeMap, BTreeSet};
use tokio_rusqlite::{rusqlite, rusqlite::OptionalExtension};

pub(super) fn validate_documents(documents: &[Document]) -> Result<()> {
    let mut kinds = BTreeSet::new();
    for document in documents {
        if !kinds.insert(document.kind()) {
            return Err(Error::InvalidStoredDocument(format!(
                "duplicate document kind {}",
                document.kind()
            )));
        }
    }
    Ok(())
}
#[derive(Clone, Copy)]
pub(super) enum DocumentOwner<'a> {
    SessionInitial(&'a str),
    TurnCommit(&'a str),
}

pub(super) fn write_documents(
    db: &rusqlite::Connection,
    owner: DocumentOwner<'_>,
    documents: &[Document],
) -> rusqlite::Result<()> {
    let (sql, owner_id) = match owner {
        DocumentOwner::SessionInitial(session_id) => (
            "INSERT INTO initial_documents(session_id, kind, version, payload_json)
             VALUES (?1, ?2, ?3, ?4)",
            session_id,
        ),
        DocumentOwner::TurnCommit(turn_id) => (
            "INSERT INTO commit_documents(turn_id, kind, version, payload_json)
             VALUES (?1, ?2, ?3, ?4)",
            turn_id,
        ),
    };
    let mut statement = db.prepare(sql)?;
    for document in documents {
        let payload = document
            .payload()
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
        statement.execute(rusqlite::params![
            owner_id,
            document.kind(),
            document.version(),
            payload
        ])?;
    }
    Ok(())
}
pub(super) fn decode_present_document(
    kind: String,
    version: u32,
    payload: &str,
) -> Result<Document> {
    Ok(Document::new(kind, version, Some(serde_json::from_str(payload)?)).check()?)
}

fn decode_document(kind: &str, raw: Option<(u32, Option<String>)>) -> Result<Option<Document>> {
    let Some((version, Some(payload))) = raw else {
        return Ok(None);
    };
    Ok(Some(decode_present_document(
        kind.to_owned(),
        version,
        &payload,
    )?))
}

enum DocumentLookup {
    MissingSession,
    Invisible,
    Visible(Option<(u32, Option<String>)>),
}

pub(crate) fn read_boundary(
    db: &rusqlite::Connection,
    session_id: &str,
) -> rusqlite::Result<Boundary> {
    db.query_row(
        "SELECT h.last_turn_id, s.context_revision FROM session_last_turns h
        JOIN sessions s ON s.id=h.session_id WHERE s.id=?1",
        [session_id],
        |row| {
            Ok(Boundary {
                session_id: session_id.into(),
                head: row.get(0)?,
                context_revision: row.get(1)?,
            })
        },
    )
}

impl Storage {
    pub async fn boundary(&self, session_id: &str) -> Result<Boundary> {
        Ok(self.get_session(session_id).await?.boundary())
    }
    /// Return the last document at/before this head, never a newer or sibling commit.
    /// A tombstone stops inheritance; missing documents inherit through this branch only.
    pub async fn document_at(&self, boundary: &Boundary, kind: &str) -> Result<Option<Document>> {
        let query_boundary = boundary.clone();
        let kind_owned = kind.to_owned();
        let raw = self
            .connection
            .call(move |db| {
                let boundary = query_boundary;
                let Some(head): Option<Option<String>> = db
                    .query_row(
                        "SELECT last_turn_id FROM session_last_turns WHERE session_id = ?1",
                        [&boundary.session_id],
                        |r| r.get(0),
                    )
                    .optional()?
                else {
                    return Ok(DocumentLookup::MissingSession);
                };
                if let Some(at) = &boundary.head
                    && boundary.head != head
                {
                    let visible: bool = db.query_row(
                        "WITH RECURSIVE chain(id, parent_turn_id) AS (
                            SELECT id, parent_turn_id FROM turns WHERE id = ?1
                            UNION ALL
                            SELECT t.id, t.parent_turn_id
                            FROM turns t
                            JOIN chain c ON t.id = c.parent_turn_id
                        )
                        SELECT EXISTS(SELECT 1 FROM chain WHERE id = ?2)",
                        rusqlite::params![head, at],
                        |r| r.get(0),
                    )?;
                    if !visible {
                        return Ok(DocumentLookup::Invisible);
                    }
                }
                let saved = if let Some(at) = &boundary.head {
                    db.query_row(
                        "WITH RECURSIVE chain(id, parent_turn_id, depth) AS (
                            SELECT id, parent_turn_id, 0 FROM turns WHERE id = ?1
                            UNION ALL
                            SELECT t.id, t.parent_turn_id, c.depth + 1
                            FROM turns t
                            JOIN chain c ON t.id = c.parent_turn_id
                        )
                        SELECT d.version, d.payload_json
                        FROM chain c
                        JOIN commit_documents d ON d.turn_id = c.id
                        WHERE d.kind = ?2
                        ORDER BY c.depth
                        LIMIT 1",
                        rusqlite::params![at, kind_owned],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?
                } else {
                    None
                };
                if saved.is_some() {
                    return Ok(DocumentLookup::Visible(saved));
                }
                let initial = db
                    .query_row(
                        "SELECT version, payload_json
                         FROM initial_documents
                         WHERE session_id = ?1 AND kind = ?2",
                        rusqlite::params![boundary.session_id, kind_owned],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                Ok(DocumentLookup::Visible(initial))
            })
            .await?;
        match raw {
            DocumentLookup::MissingSession => {
                Err(Error::SessionNotFound(boundary.session_id.clone()))
            }
            DocumentLookup::Invisible => Err(Error::TurnNotFound(
                boundary.head.clone().unwrap_or_default(),
            )),
            DocumentLookup::Visible(raw) => decode_document(kind, raw),
        }
    }
    /// Exact commit lookup for component-selected history, without ancestor fallback.
    pub async fn documents_at_turns(
        &self,
        turn_ids: &[String],
        kind: &str,
    ) -> Result<BTreeMap<String, Document>> {
        let ids = turn_ids.to_vec();
        let kind_owned = kind.to_owned();
        let rows = self
            .connection
            .call(move |db| {
                let mut rows = Vec::new();
                for chunk in ids.chunks(500) {
                    let placeholders = std::iter::repeat_n("?", chunk.len())
                        .collect::<Vec<_>>()
                        .join(",");
                    let sql = format!(
                        "SELECT turn_id, version, payload_json
                         FROM commit_documents
                         WHERE kind = ? AND turn_id IN ({placeholders})"
                    );
                    let mut s = db.prepare(&sql)?;
                    let values = std::iter::once(&kind_owned).chain(chunk.iter());
                    let batch = s
                        .query_map(rusqlite::params_from_iter(values), |r| {
                            Ok((
                                r.get::<_, String>(0)?,
                                r.get::<_, u32>(1)?,
                                r.get::<_, Option<String>>(2)?,
                            ))
                        })?
                        .collect::<rusqlite::Result<Vec<_>>>()?;
                    rows.extend(batch);
                }
                Ok(rows)
            })
            .await?;
        let mut documents = BTreeMap::new();
        for (id, version, payload) in rows {
            if let Some(document) = decode_document(kind, Some((version, payload)))? {
                documents.insert(id, document);
            }
        }
        Ok(documents)
    }
}
