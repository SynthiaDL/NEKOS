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

type RawDocumentRow = (u32, Option<String>);

enum BatchDocumentLookup {
    MissingSession,
    Invisible(String),
    Visible {
        target_sources: BTreeMap<usize, Option<usize>>,
        raw_commits: BTreeMap<String, RawDocumentRow>,
        raw_initial: Option<RawDocumentRow>,
    },
}

fn is_turn_visible(
    db: &rusqlite::Connection,
    head: Option<&str>,
    target: &str,
) -> rusqlite::Result<bool> {
    db.query_row(
        "WITH RECURSIVE chain(id, parent_turn_id) AS (
            SELECT id, parent_turn_id FROM turns WHERE id = ?1
            UNION ALL
            SELECT t.id, t.parent_turn_id
            FROM turns t
            JOIN chain c ON t.id = c.parent_turn_id
        )
        SELECT EXISTS(SELECT 1 FROM chain WHERE id = ?2)",
        rusqlite::params![head, target],
        |r| r.get(0),
    )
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
                    && !is_turn_visible(db, head.as_deref(), at)?
                {
                    return Ok(DocumentLookup::Invisible);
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

    /// Resolve the inherited document of `kind` at each selected turn index along an
    /// ordered branch chain (`oldest..=newest`) under `boundary`.
    ///
    /// Matches `document_at` inheritance and tombstone semantics while replacing per-target
    /// recursive ancestor walks with chunked `IN` lookups and decoding only effective targets.
    pub async fn inherited_documents_at_turns(
        &self,
        boundary: &Boundary,
        chain_turn_ids: &[String],
        target_indices: &[usize],
        kind: &str,
    ) -> Result<BTreeMap<usize, Option<Document>>> {
        if target_indices.is_empty() {
            return Ok(BTreeMap::new());
        }
        let targets: BTreeSet<usize> = target_indices.iter().copied().collect();
        let min_target = *targets.first().expect("non-empty targets");
        let max_target = *targets.last().expect("non-empty targets");
        if max_target >= chain_turn_ids.len() {
            return Err(Error::TurnNotFound(format!("turn index {max_target}")));
        }
        let relevant = chain_turn_ids[..=max_target].to_vec();
        let chain_tail = chain_turn_ids.last().cloned();
        let query_boundary = boundary.clone();
        let kind_owned = kind.to_owned();
        let raw = self
            .connection
            .call(move |db| {
                let Some(head): Option<Option<String>> = db
                    .query_row(
                        "SELECT last_turn_id FROM session_last_turns WHERE session_id = ?1",
                        [&query_boundary.session_id],
                        |r| r.get(0),
                    )
                    .optional()?
                else {
                    return Ok(BatchDocumentLookup::MissingSession);
                };
                let Some(boundary_head) = query_boundary.head.as_deref() else {
                    return Ok(BatchDocumentLookup::Invisible(relevant[max_target].clone()));
                };
                if query_boundary.head != head
                    && !is_turn_visible(db, head.as_deref(), boundary_head)?
                {
                    return Ok(BatchDocumentLookup::Invisible(boundary_head.to_owned()));
                }
                if chain_tail.as_deref() != Some(boundary_head)
                    && !is_turn_visible(db, Some(boundary_head), &relevant[max_target])?
                {
                    return Ok(BatchDocumentLookup::Invisible(relevant[max_target].clone()));
                }

                // Scan from the tail in index-only chunks to find all commit_documents rows
                // (writes and tombstones), stopping as soon as a row at or before `min_target`
                // anchors inheritance for all requested targets.
                let mut present_turns = BTreeSet::new();
                let mut scan_start = 0usize;
                let mut chunk_end = relevant.len();
                while chunk_end > 0 {
                    let chunk_start = chunk_end.saturating_sub(500);
                    let chunk = &relevant[chunk_start..chunk_end];
                    let placeholders = std::iter::repeat_n("?", chunk.len())
                        .collect::<Vec<_>>()
                        .join(",");
                    let sql = format!(
                        "SELECT turn_id FROM commit_documents
                         WHERE kind = ? AND turn_id IN ({placeholders})"
                    );
                    let mut statement = db.prepare(&sql)?;
                    let values = std::iter::once(&kind_owned).chain(chunk.iter());
                    let found = statement
                        .query_map(rusqlite::params_from_iter(values), |r| r.get::<_, String>(0))?
                        .collect::<rusqlite::Result<Vec<_>>>()?;
                    present_turns.extend(found);
                    if chunk_start <= min_target
                        && let Some(anchor) = (chunk_start..=min_target.min(chunk_end - 1))
                            .rev()
                            .find(|&i| present_turns.contains(&relevant[i]))
                    {
                        scan_start = anchor;
                        break;
                    }
                    chunk_end = chunk_start;
                }

                let mut effective: Option<usize> = None;
                let mut target_sources = BTreeMap::new();
                let mut needed_commit_indices = BTreeSet::new();
                let mut needs_initial = false;
                for (i, turn_id) in relevant.iter().enumerate().skip(scan_start) {
                    if present_turns.contains(turn_id) {
                        effective = Some(i);
                    }
                    if targets.contains(&i) {
                        target_sources.insert(i, effective);
                        if let Some(src) = effective {
                            needed_commit_indices.insert(src);
                        } else {
                            needs_initial = true;
                        }
                    }
                }

                let needed_ids: Vec<&String> = needed_commit_indices
                    .iter()
                    .map(|&idx| &relevant[idx])
                    .collect();
                let mut raw_commits = BTreeMap::new();
                for chunk in needed_ids.chunks(500) {
                    let placeholders = std::iter::repeat_n("?", chunk.len())
                        .collect::<Vec<_>>()
                        .join(",");
                    let sql = format!(
                        "SELECT turn_id, version, payload_json
                         FROM commit_documents
                         WHERE kind = ? AND turn_id IN ({placeholders})"
                    );
                    let mut statement = db.prepare(&sql)?;
                    let values = std::iter::once(&kind_owned).chain(chunk.iter().copied());
                    let rows = statement
                        .query_map(rusqlite::params_from_iter(values), |r| {
                            Ok((
                                r.get::<_, String>(0)?,
                                r.get::<_, u32>(1)?,
                                r.get::<_, Option<String>>(2)?,
                            ))
                        })?
                        .collect::<rusqlite::Result<Vec<_>>>()?;
                    for (turn_id, version, payload) in rows {
                        raw_commits.insert(turn_id, (version, payload));
                    }
                }

                let raw_initial = if needs_initial {
                    db.query_row(
                        "SELECT version, payload_json
                         FROM initial_documents
                         WHERE session_id = ?1 AND kind = ?2",
                        rusqlite::params![query_boundary.session_id, kind_owned],
                        |r| Ok((r.get::<_, u32>(0)?, r.get::<_, Option<String>>(1)?)),
                    )
                    .optional()?
                } else {
                    None
                };

                Ok(BatchDocumentLookup::Visible {
                    target_sources,
                    raw_commits,
                    raw_initial,
                })
            })
            .await?;

        match raw {
            BatchDocumentLookup::MissingSession => {
                Err(Error::SessionNotFound(boundary.session_id.clone()))
            }
            BatchDocumentLookup::Invisible(turn_id) => Err(Error::TurnNotFound(turn_id)),
            BatchDocumentLookup::Visible {
                target_sources,
                raw_commits,
                raw_initial,
            } => {
                let initial_doc = decode_document(kind, raw_initial)?;
                let mut decoded_commits = BTreeMap::new();
                for (turn_id, row) in raw_commits {
                    decoded_commits.insert(turn_id, decode_document(kind, Some(row))?);
                }
                let mut out = BTreeMap::new();
                for (target_idx, source_idx) in target_sources {
                    let doc = match source_idx {
                        Some(src) => decoded_commits
                            .get(&chain_turn_ids[src])
                            .cloned()
                            .flatten(),
                        None => initial_doc.clone(),
                    };
                    out.insert(target_idx, doc);
                }
                Ok(out)
            }
        }
    }
}

#[cfg(test)]
#[path = "documents_tests.rs"]
mod tests;
