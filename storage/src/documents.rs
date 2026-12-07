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
mod tests {
    use super::*;
    use nekos_contracts::persistence::{AttemptKind, CheckedGenerationAttempt, CommitBatch};
    use serde_json::json;

    const TEST_KIND: &str = "test.inherited";

    async fn commit_turn(
        storage: &Storage,
        session_id: &str,
        turn_id: &str,
        turn_sequence: u64,
        documents: Vec<Document>,
    ) {
        let expected = storage.boundary(session_id).await.unwrap();
        let attempt_id = format!("attempt-{turn_id}");
        let request_id = format!("req-{turn_id}");
        storage
            .start_attempt(CheckedGenerationAttempt::running(
                attempt_id.clone(),
                session_id.to_owned(),
                request_id.clone(),
                expected.head.clone(),
                AttemptKind::Turn,
            ))
            .await
            .unwrap();
        storage
            .commit_batch(CommitBatch {
                expected,
                turn_id: turn_id.to_owned(),
                request_id,
                turn_sequence,
                user_input: format!("input-{turn_sequence}"),
                end_time: format!("2026-09-03T12:{turn_sequence:02}:00+09:00"),
                usage: vec![],
                attempt_id,
                documents,
            })
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn inherited_documents_at_turns_matches_document_at_across_writes_tombstones_and_forks() {
        let storage = Storage::open_in_memory().await.unwrap();
        let init_doc = Document::encode(TEST_KIND, 1, &json!({ "v": "init" })).unwrap();
        let session = storage
            .create_session_with_documents("2026-09-03T12:00:00+09:00", "嘉祥", vec![init_doc])
            .await
            .unwrap();

        // t1: inherits initial
        commit_turn(&storage, &session.id, "t1", 1, vec![]).await;
        // t2: writes v2
        commit_turn(
            &storage,
            &session.id,
            "t2",
            2,
            vec![Document::encode(TEST_KIND, 1, &json!({ "v": "t2" })).unwrap()],
        )
        .await;
        // t3: inherits v2
        commit_turn(&storage, &session.id, "t3", 3, vec![]).await;
        // t4: tombstone terminates inheritance
        commit_turn(
            &storage,
            &session.id,
            "t4",
            4,
            vec![Document::deleted(TEST_KIND).unwrap()],
        )
        .await;
        // t5: still terminated by tombstone (must NOT fall back to t2 or init)
        commit_turn(&storage, &session.id, "t5", 5, vec![]).await;
        // t6: writes v6
        commit_turn(
            &storage,
            &session.id,
            "t6",
            6,
            vec![Document::encode(TEST_KIND, 1, &json!({ "v": "t6" })).unwrap()],
        )
        .await;
        // t7: inherits v6
        commit_turn(&storage, &session.id, "t7", 7, vec![]).await;

        let boundary = storage.boundary(&session.id).await.unwrap();
        let chain: Vec<String> = (1..=7).map(|n| format!("t{n}")).collect();
        let targets: Vec<usize> = (0..7).collect();
        let batched = storage
            .inherited_documents_at_turns(&boundary, &chain, &targets, TEST_KIND)
            .await
            .unwrap();

        for (idx, turn_id) in chain.iter().enumerate() {
            let mut single_boundary = boundary.clone();
            single_boundary.head = Some(turn_id.clone());
            let expected = storage.document_at(&single_boundary, TEST_KIND).await.unwrap();
            assert_eq!(batched[&idx], expected, "mismatch at {turn_id}");
        }
        assert_eq!(
            batched[&0].as_ref().unwrap().payload(),
            &Some(json!({ "v": "init" }))
        );
        assert_eq!(
            batched[&1].as_ref().unwrap().payload(),
            &Some(json!({ "v": "t2" }))
        );
        assert_eq!(
            batched[&2].as_ref().unwrap().payload(),
            &Some(json!({ "v": "t2" }))
        );
        assert!(batched[&3].is_none());
        assert!(batched[&4].is_none());
        assert_eq!(
            batched[&5].as_ref().unwrap().payload(),
            &Some(json!({ "v": "t6" }))
        );
        assert_eq!(
            batched[&6].as_ref().unwrap().payload(),
            &Some(json!({ "v": "t6" }))
        );

        // Corrupt an overwritten intermediate commit (t2) and query only t6/t7:
        // effective resolution must never read or decode overwritten earlier rows.
        storage
            .connection
            .call(|db| {
                db.execute(
                    "UPDATE commit_documents SET payload_json = 'corrupt'
                     WHERE turn_id = 't2' AND kind = ?1",
                    [TEST_KIND],
                )?;
                Ok::<(), rusqlite::Error>(())
            })
            .await
            .unwrap();
        let tail_only = storage
            .inherited_documents_at_turns(&boundary, &chain, &[5, 6], TEST_KIND)
            .await
            .unwrap();
        assert_eq!(
            tail_only[&5].as_ref().unwrap().payload(),
            &Some(json!({ "v": "t6" }))
        );
        assert_eq!(
            tail_only[&6].as_ref().unwrap().payload(),
            &Some(json!({ "v": "t6" }))
        );

        // Sibling branch isolation: a turn from a sibling fork must be rejected.
        let fork = storage.fork_at(&session.id, Some("t3")).await.unwrap();
        commit_turn(&storage, &fork.id, "t4-fork", 4, vec![]).await;
        let sibling_chain = vec!["t1".into(), "t2".into(), "t3".into(), "t4-fork".into()];
        assert!(matches!(
            storage
                .inherited_documents_at_turns(&boundary, &sibling_chain, &[3], TEST_KIND)
                .await,
            Err(Error::TurnNotFound(id)) if id == "t4-fork"
        ));
    }

    #[tokio::test]
    async fn inherited_documents_at_turns_crosses_chunk_boundaries() {
        let storage = Storage::open_in_memory().await.unwrap();
        let init_doc = Document::encode(TEST_KIND, 1, &json!({ "v": "init" })).unwrap();
        let session = storage
            .create_session_with_documents("2026-09-03T12:00:00+09:00", "嘉祥", vec![init_doc])
            .await
            .unwrap();
        let session_id = session.id.clone();
        storage
            .connection
            .call(move |db| {
                let tx = db.transaction()?;
                for idx in 0..505usize {
                    let id = format!("turn-{idx:04}");
                    let parent = idx.checked_sub(1).map(|p| format!("turn-{p:04}"));
                    tx.execute(
                        "INSERT INTO turns(id, session_id, parent_turn_id, request_id, turn_sequence, user_input, end_time, usage_json)
                         VALUES(?1, ?2, ?3, ?1, ?4, '', '2026-09-03T12:00:00+09:00', '[]')",
                        rusqlite::params![id, session_id, parent, idx + 1],
                    )?;
                    if idx == 3 {
                        tx.execute(
                            "INSERT INTO commit_documents(turn_id, kind, version, payload_json)
                             VALUES(?1, ?2, 1, ?3)",
                            rusqlite::params![id, TEST_KIND, r#"{"v":"turn-3"}"#],
                        )?;
                    } else if idx == 502 {
                        tx.execute(
                            "INSERT INTO commit_documents(turn_id, kind, version, payload_json)
                             VALUES(?1, ?2, 1, NULL)",
                            rusqlite::params![id, TEST_KIND],
                        )?;
                    }
                }
                tx.execute(
                    "UPDATE session_last_turns SET last_turn_id = 'turn-0504' WHERE session_id = ?1",
                    [&session_id],
                )?;
                tx.commit()?;
                Ok::<(), rusqlite::Error>(())
            })
            .await
            .unwrap();

        let boundary = storage.boundary(&session.id).await.unwrap();
        let chain: Vec<String> = (0..505).map(|i| format!("turn-{i:04}")).collect();
        let loaded = storage
            .inherited_documents_at_turns(&boundary, &chain, &[1, 501, 503, 504], TEST_KIND)
            .await
            .unwrap();
        assert_eq!(
            loaded[&1].as_ref().unwrap().payload(),
            &Some(json!({ "v": "init" }))
        );
        assert_eq!(
            loaded[&501].as_ref().unwrap().payload(),
            &Some(json!({ "v": "turn-3" }))
        );
        assert!(loaded[&503].is_none());
        assert!(loaded[&504].is_none());
    }
}
