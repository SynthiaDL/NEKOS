//! Offline persistent-format inspection and explicit historical projections.
use crate::planning;
use anyhow::{Context, Result, bail, ensure};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Default)]
pub struct DataInspection {
    pub legacy_records: usize,
    pub legacy_locations: Vec<String>,
    pub reset_required: Vec<String>,
    pub issues: Vec<String>,
    pub opaque_documents: Vec<String>,
}
#[derive(Debug)]
struct DocumentChange {
    table: &'static str,
    owner: String,
    kind: String,
    version: u32,
    payload: Option<String>,
}
#[derive(Default)]
struct Plan {
    inspection: DataInspection,
    documents: Vec<DocumentChange>,
    usage: Vec<(&'static str, String, Option<u64>, String)>,
    clear_caches: bool,
    materialized_documents: usize,
}

fn document_payload<'a>(
    kind: &str,
    version: u32,
    payload: &str,
    turn: Option<usize>,
    turn_time: &dyn Fn(usize) -> Option<&'a str>,
    fallback_time: Option<&str>,
) -> Result<(u32, String, bool)> {
    let mut value: Value = serde_json::from_str(payload)?;
    if !kind.starts_with("nekos.") {
        return Ok((version, payload.to_owned(), false));
    }
    ensure!(!value.is_null(), "JSON null is not a tombstone");
    let mut reset = false;
    let current = match kind {
        "nekos.planning" => {
            let migrated = planning::migrate(value, version, turn, turn_time, fallback_time, true)?;
            value = migrated.0;
            reset = migrated.1;
            35
        }
        "nekos.narrative" => {
            ensure!(
                matches!(version, 1 | 2),
                "unsupported narrative version {version}"
            );
            let object = value
                .as_object_mut()
                .context("narrative must be an object")?;
            ensure!(
                object
                    .keys()
                    .all(|k| matches!(k.as_str(), "elapsed_minutes" | "narrative")
                        || (version == 1 && k == "options")),
                "unknown narrative field"
            );
            ensure!(
                object.get("narrative").is_some_and(Value::is_string),
                "invalid narrative"
            );
            if let Some(options) = object.remove("options") {
                ensure!(options.is_array(), "invalid narrative options");
            }
            let elapsed = object.entry("elapsed_minutes").or_insert(json!(0));
            ensure!(
                elapsed.as_u64().is_some_and(|v| u32::try_from(v).is_ok()),
                "invalid elapsed_minutes"
            );
            2
        }
        "nekos.response.writer" => {
            ensure!(version == 1, "unsupported writer receipt version {version}");
            let object = value.as_object().context("invalid writer receipt")?;
            ensure!(
                object
                    .keys()
                    .all(|k| matches!(k.as_str(), "model" | "message")),
                "unknown writer receipt field"
            );
            ensure!(
                object.get("model").is_some_and(Value::is_string)
                    && object
                        .get("message")
                        .is_some_and(|m| m["role"].is_string() && m["parts"].is_array()),
                "invalid writer receipt fields"
            );
            1
        }
        "nekos.options" => {
            ensure!(version == 1, "unsupported options version {version}");
            validate_options(&value)?;
            1
        }
        "nekos.expression-tasks" => {
            ensure!(
                version == 1,
                "unsupported expression cache version {version}"
            );
            ensure!(
                value["source"].is_string() && value["labels"].is_array(),
                "invalid expression cache"
            );
            1
        }
        kind if kind.starts_with("nekos.") => bail!("unknown NEKOS document kind {kind}"),
        _ => return Ok((version, payload.to_owned(), false)),
    };
    Ok((current, serde_json::to_string(&value)?, reset))
}
fn validate_options(value: &Value) -> Result<()> {
    let object = value.as_object().context("options must be an object")?;
    ensure!(
        object.keys().all(
            |k| ["player_character", "player_hint", "attempt_id", "options"].contains(&k.as_str())
        ),
        "unknown options field"
    );
    for key in ["player_character", "attempt_id"] {
        ensure!(
            object
                .get(key)
                .and_then(Value::as_str)
                .is_some_and(|s| !s.trim().is_empty()),
            "invalid options {key}"
        );
    }
    ensure!(
        object
            .get("player_hint")
            .is_none_or(|v| v.is_null() || v.is_string()),
        "invalid player_hint"
    );
    let options = value["options"]
        .as_array()
        .context("invalid options list")?;
    for option in options {
        ensure!(
            option
                .as_object()
                .is_some_and(|o| o.keys().all(|k| matches!(k.as_str(), "input" | "note")))
                && option["input"]
                    .as_str()
                    .is_some_and(|s| !s.trim().is_empty())
                && (option["note"].is_null() || option["note"].is_string()),
            "invalid suggested option"
        );
    }
    Ok(())
}
fn usage(payload: &str, list: bool) -> Result<String> {
    const USAGE_KEYS: [&str; 7] = [
        "input_tokens",
        "cached_input_tokens",
        "cache_write_input_tokens",
        "output_tokens",
        "visible_output_tokens",
        "reasoning_tokens",
        "total_tokens",
    ];
    let mut value: Value = serde_json::from_str(payload)?;
    let entries = if list {
        value
            .as_array_mut()
            .context("turn usage must be an array")?
            .iter_mut()
            .collect::<Vec<_>>()
    } else {
        vec![&mut value]
    };
    for entry in entries {
        let object = entry.as_object_mut().context("usage must be an object")?;
        for key in [
            "cache_write_input_tokens",
            "visible_output_tokens",
            "reasoning_tokens",
        ] {
            object.entry(key).or_insert(json!(0));
        }
        ensure!(
            object.keys().all(|k| USAGE_KEYS.contains(&k.as_str())),
            "unknown usage field"
        );
        for key in USAGE_KEYS {
            ensure!(
                object.get(key).and_then(Value::as_u64).is_some(),
                "invalid usage {key}"
            );
        }
    }
    Ok(serde_json::to_string(&value)?)
}

fn same_payload(a: &str, b: &str) -> bool {
    serde_json::from_str::<Value>(a).ok() == serde_json::from_str::<Value>(b).ok()
}

struct TurnMetadata {
    parent: Option<String>,
    number: usize,
    time: String,
}

struct Subtree<'a> {
    start: usize,
    end: usize,
    time: &'a str,
}

struct BranchTimes<'a> {
    positions: BTreeMap<&'a str, usize>,
    by_number: BTreeMap<usize, Vec<Subtree<'a>>>,
}

impl<'a> BranchTimes<'a> {
    fn new(turns: &'a BTreeMap<String, TurnMetadata>) -> Self {
        enum Visit<'a> {
            Enter(&'a str),
            Leave(usize),
        }
        let mut children = BTreeMap::<&str, Vec<&str>>::new();
        let mut visits = Vec::new();
        for (id, turn) in turns {
            if let Some(parent) = &turn.parent {
                children.entry(parent).or_default().push(id);
            } else {
                visits.push(Visit::Enter(id));
            }
        }
        let mut positions = BTreeMap::new();
        let mut by_number = BTreeMap::<usize, Vec<Subtree>>::new();
        // A preorder interval covers exactly one subtree. The validated graph
        // has increasing sequence numbers, so intervals for a number never nest.
        while let Some(visit) = visits.pop() {
            match visit {
                Visit::Enter(id) => {
                    let turn = &turns[id];
                    let start = positions.len();
                    positions.insert(id, start);
                    by_number.entry(turn.number).or_default().push(Subtree {
                        start,
                        end: start,
                        time: &turn.time,
                    });
                    visits.push(Visit::Leave(turn.number));
                    if let Some(descendants) = children.get(id) {
                        visits.extend(descendants.iter().map(|child| Visit::Enter(child)));
                    }
                }
                Visit::Leave(number) => {
                    by_number
                        .get_mut(&number)
                        .expect("entered number")
                        .last_mut()
                        .expect("entered subtree")
                        .end = positions.len();
                }
            }
        }
        Self {
            positions,
            by_number,
        }
    }

    fn at(&self, head: &str, number: usize) -> Option<&'a str> {
        let position = *self.positions.get(head)?;
        let ranges = self.by_number.get(&number)?;
        let i = ranges.partition_point(|range| range.start <= position);
        let ancestor = ranges.get(i.checked_sub(1)?)?;
        (position < ancestor.end).then_some(ancestor.time)
    }
}

fn plan(db: &Connection, invalidate: bool) -> Result<Plan> {
    let mut plan = Plan {
        clear_caches: invalidate,
        ..Plan::default()
    };
    // Strictly increasing parent sequence both rejects broken links and proves acyclicity.
    let invalid_graph: bool = db.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM turns t LEFT JOIN turns p ON p.id=t.parent_turn_id
            WHERE t.turn_sequence<=0 OR (t.parent_turn_id IS NOT NULL
              AND (p.id IS NULL OR p.turn_sequence>=t.turn_sequence))
        )",
        [],
        |row| row.get(0),
    )?;
    ensure!(
        !invalid_graph,
        "invalid turn graph: missing parent or non-increasing/cyclic sequence"
    );
    let mut turns_map = BTreeMap::new();
    {
        let mut q = db.prepare("SELECT id, parent_turn_id, turn_sequence, end_time FROM turns")?;
        for row in q.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, usize>(2)?,
                r.get::<_, String>(3)?,
            ))
        })? {
            let (id, parent, seq, end_time) = row?;
            turns_map.insert(
                id,
                TurnMetadata {
                    parent,
                    number: seq,
                    time: end_time,
                },
            );
        }
    }
    let branch_times = std::cell::LazyCell::new(|| BranchTimes::new(&turns_map));
    let turn_time = |head: &str, number| branch_times.at(head, number);
    let mut session_times: BTreeMap<String, String> = BTreeMap::new();
    {
        let mut q = db.prepare("SELECT id, initial_time FROM sessions")?;
        for row in q.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
            let (id, initial_time) = row?;
            session_times.insert(id, initial_time);
        }
    }
    let mut has_boundary_dependent_planning = false;
    for (table, column) in [
        ("initial_documents", "session_id"),
        ("commit_documents", "turn_id"),
    ] {
        let mut query = db.prepare(&format!(
            "SELECT {column},kind,version,payload_json FROM {table} ORDER BY {column},kind"
        ))?;
        let documents = query
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, u32>(2)?,
                    r.get::<_, Option<String>>(3)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (owner, kind, version, payload) in documents {
            let location = format!("{table}/{owner}/{kind}");
            if !kind.starts_with("nekos.") {
                plan.inspection.opaque_documents.push(location.clone());
            }
            let committed = if table == "commit_documents" {
                Some(
                    turns_map
                        .get(&owner)
                        .context("commit document references a missing turn")?,
                )
            } else {
                None
            };
            let turn = committed.map(|t| t.number);
            let fallback_time = committed
                .map(|t| t.time.as_str())
                .or_else(|| session_times.get(&owner).map(String::as_str));
            let Some(payload) = payload else {
                let current = match kind.as_str() {
                    "nekos.planning" if (16..=35).contains(&version) => 35,
                    "nekos.narrative" if (1..=2).contains(&version) => 2,
                    "nekos.response.writer" | "nekos.options" | "nekos.expression-tasks"
                        if version == 1 =>
                    {
                        1
                    }
                    k if !k.starts_with("nekos.") => version,
                    _ => {
                        plan.inspection.issues.push(format!(
                            "{location}: unsupported tombstone version {version}"
                        ));
                        continue;
                    }
                };
                if version != current {
                    plan.documents.push(DocumentChange {
                        table,
                        owner,
                        kind,
                        version: current,
                        payload: None,
                    });
                    plan.inspection.legacy_records += 1;
                    plan.inspection.legacy_locations.push(location.clone());
                }
                continue;
            };
            has_boundary_dependent_planning |=
                kind == "nekos.planning" && (16..=18).contains(&version);
            match document_payload(
                &kind,
                version,
                &payload,
                turn,
                &|number| committed.and_then(|_| turn_time(&owner, number)),
                fallback_time,
            )
            .with_context(|| location.clone())
            {
                Ok((current, converted, reset)) => {
                    if reset {
                        plan.inspection.reset_required.push(location.clone());
                    }
                    if version != current || !same_payload(&payload, &converted) {
                        plan.inspection.legacy_records += 1;
                        plan.inspection.legacy_locations.push(location.clone());
                        plan.clear_caches = true;
                        plan.documents.push(DocumentChange {
                            table,
                            owner,
                            kind,
                            version: current,
                            payload: Some(converted),
                        });
                    }
                }
                Err(error) => plan.inspection.issues.push(format!("{error:#}")),
            }
        }
    }
    // Explicit documents were already converted at their own boundary. Materialize
    // only sparse descendants that inherit a boundary-dependent legacy source.
    if has_boundary_dependent_planning {
        materialize_inherited_planning(db, &turns_map, &turn_time, &mut plan)?;
    }
    for table in ["turns", "generation_stages"] {
        let columns = if table == "turns" {
            "id,NULL"
        } else {
            "attempt_id,stage_index"
        };
        let mut rows = db.prepare(&format!("SELECT {columns},usage_json FROM {table}"))?;
        for row in rows.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<u64>>(1)?,
                r.get::<_, String>(2)?,
            ))
        })? {
            let (id, index, payload) = row?;
            let location = format!("{table}/{id}/{index:?}/usage_json");
            match usage(&payload, table == "turns") {
                Ok(converted) if !same_payload(&payload, &converted) => {
                    plan.usage.push((table, id, index, converted));
                    plan.clear_caches = true;
                    plan.inspection.legacy_records += 1;
                    plan.inspection.legacy_locations.push(location.clone());
                }
                Ok(_) => {}
                Err(error) => plan
                    .inspection
                    .issues
                    .push(format!("{table}/{id}/{index:?}/usage_json: {error:#}")),
            }
        }
    }
    if crate::migrations::table_has_column(db, "generation_stages", "cache_strategy")? {
        let version: i32 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
        let mut rows = db.prepare(
            "SELECT attempt_id, stage_index, cache_strategy
             FROM generation_stages
             WHERE cache_strategy IS NOT NULL
             ORDER BY attempt_id, stage_index",
        )?;
        for row in rows.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, u64>(1)?,
                r.get::<_, rusqlite::types::Value>(2)?,
            ))
        })? {
            let (attempt_id, stage_index, strategy) = row?;
            let location = format!("generation_stages/{attempt_id}/{stage_index}/cache_strategy");
            match strategy {
                rusqlite::types::Value::Text(ref raw)
                    if matches!(raw.as_str(), "explicit_cross_session" | "single_session_only") => {}
                rusqlite::types::Value::Text(ref raw)
                    if raw == "implicit_cross_session" && version < 15 =>
                {
                    plan.inspection.legacy_records += 1;
                    plan.inspection.legacy_locations.push(location);
                }
                other => {
                    plan.inspection.issues.push(format!(
                        "{location}: unsupported cache_strategy {other:?}"
                    ));
                }
            }
        }
    }
    let mut rows =
        db.prepare("SELECT namespace,cache_key,kind,version,payload_json FROM derived_documents")?;
    for row in rows.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, u32>(3)?,
            r.get::<_, String>(4)?,
        ))
    })? {
        let (namespace, key, kind, version, payload) = row?;
        let location = format!("derived_documents/{namespace}/{key}/{kind}");
        if kind == "nekos.balance" && namespace.starts_with("nekos.balance/") && version == 1 {
            plan.clear_caches = true;
            plan.inspection.legacy_records += 1;
            plan.inspection.legacy_locations.push(location.clone());
            continue;
        }
        if !kind.starts_with("nekos.") {
            plan.inspection.opaque_documents.push(location.clone());
        }
        match document_payload(&kind, version, &payload, None, &|_| None, None) {
            Ok((current, converted, _))
                if current != version || !same_payload(&payload, &converted) =>
            {
                plan.inspection.issues.push(format!(
                    "{location}: historical gameplay document in unsupported derived location"
                ));
            }
            Ok(_) => {}
            Err(error) => plan
                .inspection
                .issues
                .push(format!("{location}: {error:#}")),
        }
    }
    let mut conversations =
        db.prepare("SELECT scope_key,record_json FROM backend_conversations")?;
    for row in
        conversations.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
    {
        let (key, payload) = row?;
        let location = format!("backend_conversations/{key}");
        match serde_json::from_str::<Value>(&payload) {
            Ok(record) if record.is_object() => match validate_conversation(&record) {
                Ok(true) => {
                    plan.clear_caches = true;
                    plan.inspection.legacy_records += 1;
                    plan.inspection.legacy_locations.push(location);
                }
                Ok(false) => {}
                Err(error) => plan
                    .inspection
                    .issues
                    .push(format!("{location}: {error:#}")),
            },
            _ => plan
                .inspection
                .issues
                .push(format!("{location}: invalid record")),
        }
    }
    let mut caches = db.prepare("SELECT scope_key,record_json FROM backend_prefix_caches")?;
    for row in caches.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
        let (key, payload) = row?;
        let location = format!("backend_prefix_caches/{key}");
        match serde_json::from_str::<Value>(&payload) {
            Ok(record) if record.is_object() => match validate_prefix_cache(&record) {
                Ok(true) => {
                    plan.clear_caches = true;
                    plan.inspection.legacy_records += 1;
                    plan.inspection.legacy_locations.push(location);
                }
                Ok(false) => {}
                Err(error) => plan
                    .inspection
                    .issues
                    .push(format!("{location}: {error:#}")),
            },
            _ => plan
                .inspection
                .issues
                .push(format!("{location}: invalid cache record")),
        }
    }
    plan.inspection.reset_required = plan
        .inspection
        .reset_required
        .into_iter()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    Ok(plan)
}

fn materialize_inherited_planning<'a>(
    db: &Connection,
    turns_map: &BTreeMap<String, TurnMetadata>,
    turn_time: &dyn Fn(&str, usize) -> Option<&'a str>,
    plan: &mut Plan,
) -> Result<()> {
    // Propagate the nearest physical commit (including tombstones) once per edge.
    // Without such a commit, each turn falls back to its own session's initial state.
    let mut stmt = db.prepare(
        "WITH RECURSIVE ancestry(id, source) AS (
            SELECT t.id, d.turn_id FROM turns t
            LEFT JOIN commit_documents d ON d.turn_id=t.id AND d.kind='nekos.planning'
            WHERE t.parent_turn_id IS NULL
            UNION ALL
            SELECT t.id, COALESCE(d.turn_id, a.source) FROM ancestry a
            JOIN turns t ON t.parent_turn_id=a.id
            LEFT JOIN commit_documents d ON d.turn_id=t.id AND d.kind='nekos.planning'
        )
        SELECT t.id,t.turn_sequence,COALESCE(c.version,i.version),COALESCE(c.payload_json,i.payload_json)
        FROM ancestry a JOIN turns t ON t.id=a.id
        LEFT JOIN commit_documents c ON c.turn_id=a.source AND c.kind='nekos.planning'
        LEFT JOIN initial_documents i ON a.source IS NULL AND i.session_id=t.session_id AND i.kind='nekos.planning'
        WHERE a.source IS NOT t.id AND COALESCE(c.version,i.version) BETWEEN 16 AND 18
          AND COALESCE(c.payload_json,i.payload_json) IS NOT NULL ORDER BY t.id"
    )?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let number = row.get(1)?;
        let version = row.get(2)?;
        let payload: String = row.get(3)?;
        let location = format!("commit_documents/{id}/nekos.planning");
        let fallback = turns_map.get(&id).map(|t| t.time.as_str());
        match document_payload(
            "nekos.planning",
            version,
            &payload,
            Some(number),
            &|number| turn_time(&id, number),
            fallback,
        ) {
            Ok((current, converted, reset)) => {
                if reset {
                    plan.inspection.reset_required.push(location.clone());
                }
                plan.materialized_documents += 1;
                plan.documents.push(DocumentChange {
                    table: "commit_documents",
                    owner: id,
                    kind: "nekos.planning".into(),
                    version: current,
                    payload: Some(converted),
                });
                plan.inspection.legacy_records += 1;
                plan.inspection.legacy_locations.push(location);
                plan.clear_caches = true;
            }
            Err(error) => plan
                .inspection
                .issues
                .push(format!("{location}: {error:#}")),
        }
    }
    Ok(())
}

pub fn inspect(db: &Connection) -> Result<DataInspection> {
    Ok(plan(db, false)?.inspection)
}
pub fn migrate(db: &Connection, invalidate: bool, reset: bool) -> Result<crate::MigrationReport> {
    let plan = plan(db, invalidate)?;
    ensure!(
        plan.inspection.issues.is_empty(),
        "unsupported or damaged persistent records:\n{}",
        plan.inspection.issues.join("\n")
    );
    ensure!(
        reset || plan.inspection.reset_required.is_empty(),
        "unverified activities require --reset-unverified-activities:\n{}",
        plan.inspection.reset_required.join("\n")
    );
    for change in plan.documents {
        let column = if change.table == "initial_documents" {
            "session_id"
        } else {
            "turn_id"
        };
        db.execute(&format!("INSERT INTO {} ({column},kind,version,payload_json) VALUES (?1,?2,?3,?4) ON CONFLICT({column},kind) DO UPDATE SET version=excluded.version,payload_json=excluded.payload_json",change.table),params![change.owner,change.kind,change.version,change.payload])?;
    }
    for (table, id, index, payload) in plan.usage {
        if let Some(index) = index {
            db.execute(
                "UPDATE generation_stages SET usage_json=?1 WHERE attempt_id=?2 AND stage_index=?3",
                params![payload, id, index],
            )?;
        } else {
            db.execute(
                &format!("UPDATE {table} SET usage_json=?1 WHERE id=?2"),
                params![payload, id],
            )?;
        }
    }
    let mut invalidated_caches = std::collections::BTreeMap::new();
    if plan.clear_caches {
        for (category, query) in [
            ("prepared_results", "SELECT count(*) FROM prepared_results"),
            (
                "backend_conversations",
                "SELECT count(*) FROM backend_conversations",
            ),
            (
                "backend_prefix_caches",
                "SELECT count(*) FROM backend_prefix_caches",
            ),
            (
                "expression_tasks",
                "SELECT count(*) FROM derived_documents WHERE kind='nekos.expression-tasks'",
            ),
            (
                "balance",
                "SELECT count(*) FROM derived_documents WHERE kind='nekos.balance'",
            ),
        ] {
            let count: u64 = db.query_row(query, [], |r| r.get(0))?;
            invalidated_caches.insert(category.to_owned(), count);
        }
        db.execute_batch("DELETE FROM prepared_results; DELETE FROM backend_conversations; DELETE FROM backend_prefix_caches; DELETE FROM derived_documents WHERE kind IN ('nekos.expression-tasks','nekos.balance');")?;
    }
    let verified = inspect(db)?;
    ensure!(
        verified.issues.is_empty() && verified.legacy_records == 0,
        "post-migration format verification failed: {verified:?}"
    );
    Ok(crate::MigrationReport {
        changed_records: plan.inspection.legacy_records,
        reset_locations: plan.inspection.reset_required,
        backup: None,
        invalidated_caches,
        materialized_documents: plan.materialized_documents,
    })
}

fn validate_conversation(record: &Value) -> Result<bool> {
    let object = record.as_object().context("invalid conversation record")?;
    for key in [
        "key",
        "backend",
        "model",
        "invocation_id",
        "fingerprint",
        "backend_identity",
        "history_digest",
    ] {
        ensure!(
            object.get(key).is_some_and(Value::is_string),
            "invalid conversation {key}"
        );
    }
    ensure!(
        object
            .get("last_input_tokens")
            .is_some_and(|v| v.is_null() || v.is_u64()),
        "invalid conversation last_input_tokens"
    );
    for key in ["history_count", "calls"] {
        ensure!(
            object.get(key).and_then(Value::as_u64).is_some(),
            "invalid conversation {key}"
        );
    }
    ensure!(
        matches!(
            object.get("state").and_then(Value::as_str),
            Some("clean" | "pending" | "in_flight" | "stale")
        ),
        "invalid conversation state"
    );
    ensure!(
        object
            .get("handle")
            .is_none_or(|v| v.is_null() || v.is_string()),
        "invalid conversation handle"
    );
    let authority = object
        .get("authority")
        .and_then(Value::as_object)
        .context("invalid conversation authority")?;
    for key in ["session_id", "lane", "request_id"] {
        ensure!(
            authority.get(key).is_some_and(Value::is_string),
            "invalid authority {key}"
        );
    }
    ensure!(
        authority
            .get("context_revision")
            .and_then(Value::as_u64)
            .is_some(),
        "invalid context revision"
    );
    for key in ["parent_turn_id", "attempt_id"] {
        ensure!(
            authority
                .get(key)
                .is_none_or(|v| v.is_null() || v.is_string()),
            "invalid authority {key}"
        );
    }
    ensure!(
        authority
            .get("committed_turn_ids")
            .and_then(Value::as_array)
            .is_some_and(|a| a.iter().all(Value::is_string)),
        "invalid authority committed turns"
    );
    let has_v11_fields = object.contains_key("anchor_entry_id")
        || object.contains_key("synced_entry_ids")
        || object.contains_key("compaction_generation")
        || object.contains_key("last_used_at");
    let has_legacy_fields = object.contains_key("seed_chars")
        || object.contains_key("cold_input_tokens")
        || object.contains_key("growth_tokens");
    if has_v11_fields && !has_legacy_fields {
        ensure!(
            object.get("owner_id").is_some_and(Value::is_string),
            "invalid owner_id"
        );
        ensure!(
            object
                .get("anchor_entry_id")
                .is_some_and(|v| v.is_null() || v.is_string()),
            "invalid conversation anchor_entry_id"
        );
        ensure!(
            object
                .get("synced_entry_ids")
                .and_then(Value::as_array)
                .is_some_and(|a| a.iter().all(Value::is_string)),
            "invalid conversation synced_entry_ids"
        );
        ensure!(
            object
                .get("compaction_generation")
                .and_then(Value::as_u64)
                .is_some(),
            "invalid conversation compaction_generation"
        );
        ensure!(
            object
                .get("last_used_at")
                .is_some_and(|v| v.is_null() || v.is_i64()),
            "invalid conversation last_used_at"
        );
        if let Some(sealed) = object.get("sealed_prefix_count") {
            ensure!(
                sealed.is_null() || sealed.as_u64().is_some(),
                "invalid conversation sealed_prefix_count"
            );
            if object.get("backend").and_then(Value::as_str) != Some("antigravity") {
                ensure!(
                    sealed.is_null(),
                    "non-antigravity conversation must not carry sealed_prefix_count"
                );
            }
            return Ok(true);
        }
        return Ok(false);
    }
    if has_legacy_fields && !has_v11_fields {
        ensure!(
            object.get("owner_id").is_none_or(Value::is_string),
            "invalid owner_id"
        );
        for key in ["seed_chars", "cold_input_tokens", "growth_tokens"] {
            ensure!(
                object.get(key).and_then(Value::as_u64).is_some(),
                "invalid conversation {key}"
            );
        }
        return Ok(true);
    }
    bail!("invalid conversation schema version")
}

fn validate_prefix_cache(record: &Value) -> Result<bool> {
    let object = record.as_object().context("invalid cache record")?;
    if let Some(kind) = object.get("kind") {
        match kind.as_str() {
            Some("implicit_anchor") => {
                ensure!(
                    object.keys().all(|k| matches!(
                        k.as_str(),
                        "kind"
                            | "anchor_entry_id"
                            | "active_turns"
                            | "compaction_generation"
                            | "last_input_tokens"
                            | "last_used_at"
                    )),
                    "invalid cache record"
                );
                ensure!(
                    object
                        .get("anchor_entry_id")
                        .is_some_and(|v| v.is_null() || v.is_string())
                        && object.get("active_turns").and_then(Value::as_u64).is_some()
                        && object
                            .get("compaction_generation")
                            .and_then(Value::as_u64)
                            .is_some()
                        && object
                            .get("last_input_tokens")
                            .is_some_and(|v| v.is_null() || v.is_u64())
                        && object
                            .get("last_used_at")
                            .is_some_and(|v| v.is_null() || v.is_i64()),
                    "invalid cache record"
                );
                return Ok(false);
            }
            Some("explicit_remote") => {
                ensure!(
                    object.keys().all(|k| matches!(
                        k.as_str(),
                        "kind"
                            | "name"
                            | "expires_at"
                            | "cached_tokens"
                            | "anchor_entry_id"
                            | "synced_entry_ids"
                            | "message_count"
                            | "digest"
                            | "compaction_generation"
                            | "last_input_tokens"
                    )),
                    "invalid cache record"
                );
                ensure!(
                    object.get("name").is_some_and(Value::is_string)
                        && object.get("expires_at").is_some_and(Value::is_string)
                        && object
                            .get("cached_tokens")
                            .and_then(Value::as_u64)
                            .is_some()
                        && object
                            .get("anchor_entry_id")
                            .is_some_and(|v| v.is_null() || v.is_string())
                        && object
                            .get("synced_entry_ids")
                            .and_then(Value::as_array)
                            .is_some_and(|a| a.iter().all(Value::is_string))
                        && object
                            .get("message_count")
                            .and_then(Value::as_u64)
                            .is_some()
                        && object.get("digest").is_some_and(Value::is_string)
                        && object
                            .get("compaction_generation")
                            .and_then(Value::as_u64)
                            .is_some()
                        && object
                            .get("last_input_tokens")
                            .is_some_and(|v| v.is_null() || v.is_u64()),
                    "invalid cache record"
                );
                return Ok(false);
            }
            _ => bail!("invalid cache record"),
        }
    }
    ensure!(
        object.keys().all(|k| matches!(
            k.as_str(),
            "name" | "expires_at" | "cached_tokens" | "message_count" | "digest"
        )) && object.get("name").is_some_and(Value::is_string)
            && object.get("expires_at").is_some_and(Value::is_string)
            && object
                .get("cached_tokens")
                .and_then(Value::as_u64)
                .is_some()
            && object
                .get("message_count")
                .and_then(Value::as_u64)
                .is_some()
            && object.get("digest").is_some_and(Value::is_string),
        "invalid cache record"
    );
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn branch_times_only_resolves_ancestors_of_the_document() {
        let turns = [
            ("root", None, 1),
            ("left", Some("root"), 2),
            ("left-tip", Some("left"), 5),
            ("right", Some("root"), 2),
            ("right-tip", Some("right"), 4),
            ("other-root", None, 1),
        ]
        .into_iter()
        .map(|(id, parent, number)| {
            (
                id.to_owned(),
                TurnMetadata {
                    parent: parent.map(str::to_owned),
                    number,
                    time: id.to_owned(),
                },
            )
        })
        .collect();
        let times = BranchTimes::new(&turns);
        for head in turns.keys() {
            for number in 0..=6 {
                let expected = std::iter::successors(turns.get(head), |turn| {
                    turn.parent.as_ref().and_then(|id| turns.get(id))
                })
                .find(|turn| turn.number == number)
                .map(|turn| turn.time.as_str());
                assert_eq!(
                    times.at(head, number),
                    expected,
                    "head={head}, number={number}"
                );
            }
        }
    }
}
