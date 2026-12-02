//! Standalone offline read-only SQLite database audit engine.

use nekos_contracts::Usage;
use nekos_inference::backends::version::{SemVer, is_cli_backend, parse_cli_version};
use rusqlite::{Connection, OpenFlags, types::Value};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;
use time::{Date, OffsetDateTime, format_description, format_description::well_known::Rfc3339};

const AUDIT_COLUMNS: [&str; 8] = [
    "cli_version",
    "instructions_bytes",
    "session_reused",
    "physical_input_tokens",
    "context_window",
    "cache_strategy",
    "prefix_cache_key",
    "compacted",
];
const UNSETTLED_CONVERSATION_STATES: [&str; 2] = ["in_flight", "pending"];
const BILLING_SPIKE_MIN_RATIO: u64 = 3;
const BILLING_SPIKE_MIN_DELTA: u64 = 20_000;
const CACHE_RATIO_PREV_MIN: f64 = 0.4;
const CACHE_RATIO_DROP_FACTOR: f64 = 0.5;
const PROMPT_BLOAT_BYTE_MULTIPLIER: f64 = 1.2;
const PROMPT_BLOAT_EXTRA_TOKENS: u64 = 2_000;
const BASELINE_DRIFT_RATIO_FACTOR: f64 = 1.5;
const BASELINE_DRIFT_EXTRA_TOKENS: f64 = 1_000.0;
const COLD_START_CHURN_THRESHOLD: usize = 3;
const COMPACTION_ESTIMATOR_MIN_BYTES: u64 = 20_000;
const COMPACTION_ESTIMATOR_MIN_SAMPLES: usize = 3;
const COMPACTION_ESTIMATOR_MAX_RELATIVE_ERROR: f64 = 0.35;

#[derive(Debug, Clone, Default)]
pub struct AuditFilters {
    pub backend: Option<String>,
    pub session: Option<String>,
    pub since: Option<i64>,
    pub since_raw: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuditFiltersReport {
    pub backend: Option<String>,
    pub session: Option<String>,
    pub since: Option<i64>,
    pub since_raw: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetectorCategory {
    CacheUsage,
    PromptInjection,
    CliVersion,
    SessionStability,
    ContextWindow,
}

impl DetectorCategory {
    pub const ALL: [Self; 5] = [
        Self::CacheUsage,
        Self::PromptInjection,
        Self::CliVersion,
        Self::SessionStability,
        Self::ContextWindow,
    ];

    pub const fn chinese_label(self) -> &'static str {
        match self {
            Self::CacheUsage => "缓存使用异常",
            Self::PromptInjection => "系统提示词覆盖 / 隐式注入检测",
            Self::CliVersion => "CLI 版本审计",
            Self::SessionStability => "会话稳定性异常",
            Self::ContextWindow => "模型上下文窗口水位异常",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnomalyKind {
    CacheMissOnReuse,
    CacheRatioDrop,
    UsageInvariantViolation,
    CumulativeBillingSpike,
    PromptBloat,
    VersionBaselineDrift,
    MissingCliVersion,
    SessionColdStartChurn,
    EphemeralBaseColdRebuild,
    ConversationStuckState,
    ContextWindowNearLimit,
    ContextWindowExceeded,
    CompactionEstimatorDrift,
}

impl AnomalyKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CacheMissOnReuse => "cache_miss_on_reuse",
            Self::CacheRatioDrop => "cache_ratio_drop",
            Self::UsageInvariantViolation => "usage_invariant_violation",
            Self::CumulativeBillingSpike => "cumulative_billing_spike",
            Self::PromptBloat => "prompt_bloat",
            Self::VersionBaselineDrift => "version_baseline_drift",
            Self::MissingCliVersion => "missing_cli_version",
            Self::EphemeralBaseColdRebuild => "ephemeral_base_cold_rebuild",
            Self::SessionColdStartChurn => "session_cold_start_churn",
            Self::ConversationStuckState => "conversation_stuck_state",
            Self::ContextWindowNearLimit => "context_window_near_limit",
            Self::ContextWindowExceeded => "context_window_exceeded",
            Self::CompactionEstimatorDrift => "compaction_estimator_drift",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CliVersionRecordStatus {
    Recorded,
    Unparseable,
    Missing,
    NotApplicable,
}

impl CliVersionRecordStatus {
    pub const fn chinese_label(self) -> &'static str {
        match self {
            Self::Recorded => "已记录",
            Self::Unparseable => "无法解析",
            Self::Missing => "缺失",
            Self::NotApplicable => "不适用",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CliVersionSummary {
    pub backend: String,
    pub cli_version: Option<String>,
    pub stage_count: usize,
    pub status: CliVersionRecordStatus,
    pub anomaly_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CacheStrategySummary {
    pub backend: String,
    pub cache_strategy: Option<String>,
    pub stage_count: usize,
    pub reused_count: usize,
    pub compacted_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CompactionEstimatorAudit {
    pub backend: String,
    pub samples: usize,
    pub median_tokens_per_byte: f64,
    pub expected_tokens_per_byte: f64,
    pub relative_error_percent: f64,
    pub drifted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Anomaly {
    pub kind: AnomalyKind,
    pub detector: DetectorCategory,
    pub backend: String,
    pub model: Option<String>,
    pub stage: Option<String>,
    pub session_id: Option<String>,
    pub attempt_id: Option<String>,
    pub stage_index: Option<i64>,
    pub cli_version: Option<String>,
    pub scope_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_strategy: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compacted: Option<bool>,
    pub created_at: Option<i64>,
    pub message: String,
    pub details: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AuditReport {
    pub db_path: String,
    pub schema_version: i32,
    pub audit_columns_present: bool,
    pub missing_audit_columns: Vec<String>,
    pub filters: AuditFiltersReport,
    pub scanned_stages: usize,
    pub unattributed_base_syncs: usize,
    pub scanned_conversations: usize,
    pub cli_version_summary: Vec<CliVersionSummary>,
    pub cache_strategy_summary: Vec<CacheStrategySummary>,
    pub compaction_estimator_audit: Vec<CompactionEstimatorAudit>,
    pub anomalies: Vec<Anomaly>,
}

#[derive(Debug)]
struct StageRow {
    attempt_id: String,
    stage_index: i64,
    session_id: Option<String>,
    stage: String,
    backend: String,
    model: String,
    has_input: bool,
    input_bytes: u64,
    output_non_empty: bool,
    usage_json: String,
    usage: Result<Usage, String>,
    created_at: i64,
    cli_version: Option<String>,
    instructions_bytes: Option<u64>,
    session_reused: Option<bool>,
    physical_input_tokens: Option<u64>,
    cache_strategy: Option<String>,
    prefix_cache_key: Option<String>,
    compacted: Option<bool>,
    previous_base_attempt: Option<String>,
    context_diagnostic: Option<serde_json::Value>,
}

impl StageRow {
    fn unattributed_base_sync(&self) -> bool {
        self.prefix_cache_key.is_none() && self.stage == "ephemeral_base_sync"
    }

    fn normalized_cli_version(&self) -> Option<String> {
        self.cli_version
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    }

    fn effective_sent_bytes(&self) -> u64 {
        self.instructions_bytes
            .unwrap_or(0)
            .saturating_add(self.input_bytes)
    }
}

#[derive(Debug)]
struct ConversationRow {
    scope_key: String,
    backend: String,
    model: String,
    session_id: String,
    lane: String,
    state: String,
    attempt_id: Option<String>,
    updated_at: i64,
    attempt_status: Option<String>,
}

/// Parse a `--since` timestamp argument as Unix seconds, RFC3339, or `YYYY-MM-DD` (UTC midnight).
pub fn parse_since_timestamp(raw: &str) -> Result<i64, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("--since 时间戳不能为空".into());
    }
    if let Ok(seconds) = trimmed.parse::<i64>() {
        return Ok(seconds);
    }
    if let Ok(dt) = OffsetDateTime::parse(trimmed, &Rfc3339) {
        return Ok(dt.unix_timestamp());
    }
    let date_format = format_description::parse_borrowed::<2>("[year]-[month]-[day]")
        .map_err(|err| format!("内部日期格式解析失败: {err}"))?;
    if let Ok(date) = Date::parse(trimmed, &date_format) {
        let dt = date
            .with_hms(0, 0, 0)
            .map_err(|err| format!("构造日期时间失败: {err}"))?
            .assume_utc();
        return Ok(dt.unix_timestamp());
    }
    Err(format!(
        "无法解析 --since 时间戳 `{raw}`：请提供 Unix 秒级时间戳、RFC3339（如 2026-11-19T00:00:00Z）或 YYYY-MM-DD"
    ))
}

/// Open the SQLite database strictly in read-only mode and run all offline audit detectors.
pub fn audit_database(db_path: &Path, filters: &AuditFilters) -> Result<AuditReport, String> {
    if !db_path.exists() {
        return Err(format!("数据库文件不存在: {}", db_path.display()));
    }
    let conn = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|err| format!("无法以只读方式打开数据库 {}: {err}", db_path.display()))?;

    let schema_version: i32 = conn
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(|err| format!("读取 PRAGMA user_version 失败: {err}"))?;

    let stage_columns = table_columns(&conn, "generation_stages")?;
    let has_attempts_table = table_exists(&conn, "generation_attempts")?;
    let has_conversations_table = table_exists(&conn, "backend_conversations")?;

    let missing_audit_columns: Vec<String> = AUDIT_COLUMNS
        .iter()
        .filter(|col| !stage_columns.contains(**col))
        .map(|col| (*col).to_owned())
        .collect();
    let audit_columns_present = !stage_columns.is_empty() && missing_audit_columns.is_empty();

    let stages = if stage_columns.is_empty() {
        Vec::new()
    } else {
        load_stages(&conn, &stage_columns, has_attempts_table, filters)?
    };
    let conversations = if has_conversations_table {
        load_conversations(&conn, filters, has_attempts_table)?
    } else {
        Vec::new()
    };

    let mut anomalies = Vec::new();
    detect_cache_usage_anomalies(&stages, &mut anomalies);
    detect_prompt_injection_anomalies(&stages, &mut anomalies);
    detect_cli_version_anomalies(&stages, &mut anomalies);
    detect_session_stability_anomalies(&stages, &conversations, &mut anomalies);
    detect_context_window_anomalies(&stages, &mut anomalies);
    let compaction_estimator_audit = audit_compaction_estimator(&stages, &mut anomalies);

    let cli_version_summary = build_cli_version_summary(&stages, &anomalies);
    let cache_strategy_summary = build_cache_strategy_summary(&stages);

    Ok(AuditReport {
        db_path: db_path.display().to_string(),
        schema_version,
        audit_columns_present,
        missing_audit_columns,
        filters: AuditFiltersReport {
            backend: filters.backend.clone(),
            session: filters.session.clone(),
            since: filters.since,
            since_raw: filters.since_raw.clone(),
        },
        scanned_stages: stages.len(),
        unattributed_base_syncs: stages.iter().filter(|s| s.unattributed_base_sync()).count(),
        scanned_conversations: conversations.len(),
        cli_version_summary,
        cache_strategy_summary,
        compaction_estimator_audit,
        anomalies,
    })
}

fn table_exists(conn: &Connection, table: &str) -> Result<bool, String> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
        [table],
        |row| row.get(0),
    )
    .map_err(|err| format!("检查数据表 {table} 失败: {err}"))
}

fn table_columns(conn: &Connection, table: &str) -> Result<BTreeSet<String>, String> {
    if !table_exists(conn, table)? {
        return Ok(BTreeSet::new());
    }
    let query = format!("PRAGMA table_info({table})");
    let mut stmt = conn
        .prepare(&query)
        .map_err(|err| format!("查询 {table} 列信息失败: {err}"))?;
    let rows = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(|err| format!("读取 {table} 列信息失败: {err}"))?;
    let mut cols = BTreeSet::new();
    for col in rows {
        cols.insert(col.map_err(|err| format!("解析 {table} 列名失败: {err}"))?);
    }
    Ok(cols)
}

fn load_stages(
    conn: &Connection,
    columns: &BTreeSet<String>,
    has_attempts_table: bool,
    filters: &AuditFilters,
) -> Result<Vec<StageRow>, String> {
    let backend_col = if columns.contains("backend") {
        "gs.backend"
    } else if columns.contains("provider") {
        "gs.provider"
    } else {
        return Err("generation_stages 表缺少 backend/provider 列".into());
    };
    let input_expr = if columns.contains("input") {
        "gs.input"
    } else {
        "NULL"
    };
    let cli_version_expr = if columns.contains("cli_version") {
        "gs.cli_version"
    } else {
        "NULL"
    };
    let instructions_bytes_expr = if columns.contains("instructions_bytes") {
        "gs.instructions_bytes"
    } else {
        "NULL"
    };
    let session_reused_expr = if columns.contains("session_reused") {
        "gs.session_reused"
    } else {
        "NULL"
    };
    let session_expr = if has_attempts_table {
        "ga.session_id"
    } else {
        "NULL"
    };
    let join_clause = if has_attempts_table {
        "LEFT JOIN generation_attempts ga ON ga.id = gs.attempt_id"
    } else {
        ""
    };

    // Earlier warning payloads did not label adoption. The preceding local replay
    // stage is still available even when the caller filters by the remote backend.
    let previous_backend = if columns.contains("backend") {
        "prior.backend"
    } else {
        "prior.provider"
    };
    let cache_strategy_expr = if columns.contains("cache_strategy") {
        "gs.cache_strategy"
    } else {
        "NULL"
    };
    let compacted_expr = if columns.contains("compacted") {
        "gs.compacted"
    } else {
        "NULL"
    };
    let physical_input_tokens_expr = if columns.contains("physical_input_tokens") {
        "gs.physical_input_tokens"
    } else {
        "NULL"
    };
    // Compare even the first cold start inside --since with earlier syncs. The
    // runtime key already includes the session, backend, model and configuration.
    let prefix_key_col = if columns.contains("prefix_cache_key") {
        Some("prefix_cache_key")
    } else if columns.contains("ephemeral_base_key") {
        Some("ephemeral_base_key")
    } else {
        None
    };
    let not_compacted_cond = if columns.contains("compacted") {
        " AND COALESCE(gs.compacted, 0) = 0"
    } else {
        ""
    };
    let (prefix_key_expr, previous_base_expr) = match prefix_key_col {
        Some(col) => (
            format!("gs.{col}"),
            format!(
                "CASE WHEN gs.stage = 'ephemeral_base_sync' AND gs.{col} IS NOT NULL AND gs.session_reused = 0{not_compacted_cond} THEN (
                    SELECT prior.attempt_id FROM generation_stages prior
                    WHERE prior.stage = 'ephemeral_base_sync'
                      AND prior.{col} = gs.{col}
                      AND (prior.created_at, prior.attempt_id, prior.stage_index)
                        < (gs.created_at, gs.attempt_id, gs.stage_index)
                    ORDER BY prior.created_at DESC, prior.attempt_id DESC, prior.stage_index DESC LIMIT 1
                 ) END"
            ),
        ),
        None => ("NULL".to_owned(), "NULL".to_owned()),
    };
    let mut sql = format!(
        "SELECT gs.attempt_id, gs.stage_index, {session_expr}, gs.stage, {backend_col}, gs.model, \
         {input_expr}, gs.output, gs.usage_json, gs.created_at, \
         {cli_version_expr}, {instructions_bytes_expr}, {session_reused_expr}, \
         CASE WHEN gs.stage = 'context_warning' AND gs.model = 'context_guard' THEN EXISTS ( \
             SELECT 1 FROM generation_stages prior WHERE prior.attempt_id = gs.attempt_id \
             AND prior.stage_index = gs.stage_index - 1 AND {previous_backend} = 'local' AND prior.model = 'prewarm' \
         ) ELSE 0 END, {prefix_key_expr}, {previous_base_expr}, {cache_strategy_expr}, {compacted_expr}, \
         {physical_input_tokens_expr} \
         FROM generation_stages gs {join_clause}"
    );

    let mut conditions = Vec::new();
    let mut params: Vec<Value> = Vec::new();
    if let Some(backend) = &filters.backend {
        params.push(Value::Text(backend.clone()));
        conditions.push(format!(
            "CASE WHEN {backend_col} = 'local' AND gs.model = 'context_guard' AND json_valid(gs.output) \
             THEN coalesce(json_extract(gs.output, '$.backend'), {backend_col}) ELSE {backend_col} END = ?{}",
            params.len()
        ));
    }
    if let Some(session) = &filters.session {
        if has_attempts_table {
            params.push(Value::Text(session.clone()));
            conditions.push(format!("ga.session_id = ?{}", params.len()));
        } else {
            return Ok(Vec::new());
        }
    }
    if let Some(since) = filters.since {
        params.push(Value::Integer(since));
        conditions.push(format!("gs.created_at >= ?{}", params.len()));
    }
    if !conditions.is_empty() {
        let _ = write!(sql, " WHERE {}", conditions.join(" AND "));
    }
    sql.push_str(" ORDER BY gs.created_at ASC, gs.attempt_id ASC, gs.stage_index ASC");

    let mut stmt = conn
        .prepare(&sql)
        .map_err(|err| format!("准备 generation_stages 查询失败: {err}"))?;
    let rows = stmt
        .query_map(rusqlite::params_from_iter(params), |row| {
            let input: Option<String> = row.get(6)?;
            let output: String = row.get(7)?;
            let usage_json: String = row.get(8)?;
            let instructions_bytes_raw: Option<i64> = row.get(11)?;
            let session_reused_raw: Option<i64> = row.get(12)?;
            let usage = serde_json::from_str::<Usage>(&usage_json).map_err(|err| err.to_string());
            let instructions_bytes = instructions_bytes_raw.and_then(|v| u64::try_from(v).ok());
            let session_reused = match session_reused_raw {
                Some(0) => Some(false),
                Some(1) => Some(true),
                _ => None,
            };
            let backend: String = row.get(4)?;
            let model: String = row.get(5)?;
            let replayed_warning: bool = row.get(13)?;
            let context_diagnostic =
                if backend == "local" && model == "context_guard" && !replayed_warning {
                    serde_json::from_str(&output).ok()
                } else {
                    None
                };
            let compacted_raw: Option<i64> = row.get(17)?;
            let compacted = match compacted_raw {
                Some(0) => Some(false),
                Some(1) => Some(true),
                _ => None,
            };
            let physical_input_tokens_raw: Option<i64> = row.get(18)?;
            let physical_input_tokens =
                physical_input_tokens_raw.and_then(|v| u64::try_from(v).ok());
            Ok(StageRow {
                attempt_id: row.get(0)?,
                stage_index: row.get(1)?,
                session_id: row.get(2)?,
                stage: row.get(3)?,
                backend,
                model,
                has_input: input.is_some(),
                input_bytes: input.as_deref().map_or(0, |s| s.len() as u64),
                output_non_empty: !output.is_empty(),
                usage_json,
                usage,
                created_at: row.get(9)?,
                cli_version: row.get(10)?,
                instructions_bytes,
                session_reused,
                physical_input_tokens,
                cache_strategy: row.get(16)?,
                prefix_cache_key: row.get(14)?,
                compacted,
                previous_base_attempt: row.get(15)?,
                context_diagnostic,
            })
        })
        .map_err(|err| format!("执行 generation_stages 查询失败: {err}"))?;

    let mut result = Vec::new();
    for row in rows {
        result.push(row.map_err(|err| format!("读取 generation_stages 行失败: {err}"))?);
    }
    Ok(result)
}

fn load_conversations(
    conn: &Connection,
    filters: &AuditFilters,
    has_attempts_table: bool,
) -> Result<Vec<ConversationRow>, String> {
    let attempt_status = if has_attempts_table {
        "(SELECT status FROM generation_attempts WHERE id = backend_conversations.attempt_id)"
    } else {
        "NULL"
    };
    let mut sql = format!(
        "SELECT scope_key, backend, model, session_id, lane, state, attempt_id, updated_at,
                {attempt_status} FROM backend_conversations"
    );
    let mut conditions = Vec::new();
    let mut params: Vec<Value> = Vec::new();
    if let Some(backend) = &filters.backend {
        params.push(Value::Text(backend.clone()));
        conditions.push(format!("backend = ?{}", params.len()));
    }
    if let Some(session) = &filters.session {
        params.push(Value::Text(session.clone()));
        conditions.push(format!("session_id = ?{}", params.len()));
    }
    if let Some(since) = filters.since {
        params.push(Value::Integer(since));
        conditions.push(format!("updated_at >= ?{}", params.len()));
    }
    if !conditions.is_empty() {
        let _ = write!(sql, " WHERE {}", conditions.join(" AND "));
    }
    sql.push_str(" ORDER BY updated_at ASC, scope_key ASC");

    let mut stmt = conn
        .prepare(&sql)
        .map_err(|err| format!("准备 backend_conversations 查询失败: {err}"))?;
    let rows = stmt
        .query_map(rusqlite::params_from_iter(params), |row| {
            Ok(ConversationRow {
                scope_key: row.get(0)?,
                backend: row.get(1)?,
                model: row.get(2)?,
                session_id: row.get(3)?,
                lane: row.get(4)?,
                state: row.get(5)?,
                attempt_id: row.get(6)?,
                updated_at: row.get(7)?,
                attempt_status: row.get(8)?,
            })
        })
        .map_err(|err| format!("执行 backend_conversations 查询失败: {err}"))?;

    let mut result = Vec::new();
    for row in rows {
        result.push(row.map_err(|err| format!("读取 backend_conversations 行失败: {err}"))?);
    }
    Ok(result)
}

fn stage_anomaly(
    stage: &StageRow,
    kind: AnomalyKind,
    detector: DetectorCategory,
    message: String,
    details: serde_json::Value,
) -> Anomaly {
    Anomaly {
        kind,
        detector,
        backend: stage.backend.clone(),
        model: Some(stage.model.clone()),
        stage: Some(stage.stage.clone()),
        session_id: stage.session_id.clone(),
        attempt_id: Some(stage.attempt_id.clone()),
        stage_index: Some(stage.stage_index),
        cli_version: stage.normalized_cli_version(),
        scope_key: stage.prefix_cache_key.clone(),
        cache_strategy: stage.cache_strategy.clone(),
        compacted: stage.compacted,
        created_at: Some(stage.created_at),
        message,
        details,
    }
}

fn detect_cache_usage_anomalies(stages: &[StageRow], anomalies: &mut Vec<Anomaly>) {
    // Per-stage checks: usage invariants and reused-session cache misses.
    for stage in stages {
        let usage = match &stage.usage {
            Ok(usage) => usage,
            Err(err) => {
                anomalies.push(stage_anomaly(
                    stage,
                    AnomalyKind::UsageInvariantViolation,
                    DetectorCategory::CacheUsage,
                    format!("usage_json 无法解析为完整 Usage 结构: {err}"),
                    serde_json::json!({
                        "reason": "invalid_usage_json",
                        "error": err,
                        "usage_json": stage.usage_json,
                    }),
                ));
                continue;
            }
        };

        if stage.backend != "local" && stage.output_non_empty && *usage == Usage::ZERO {
            anomalies.push(stage_anomaly(
                stage,
                AnomalyKind::UsageInvariantViolation,
                DetectorCategory::CacheUsage,
                "非空输出但模型 Usage 全为零".into(),
                serde_json::json!({
                    "reason": "non_empty_output_zero_usage",
                    "usage": usage,
                }),
            ));
        }

        if usage.cached_input_tokens > usage.input_tokens {
            anomalies.push(stage_anomaly(
                stage,
                AnomalyKind::UsageInvariantViolation,
                DetectorCategory::CacheUsage,
                format!(
                    "cached_input_tokens ({}) 大于 input_tokens ({})",
                    usage.cached_input_tokens, usage.input_tokens
                ),
                serde_json::json!({
                    "reason": "cached_exceeds_input",
                    "input_tokens": usage.input_tokens,
                    "cached_input_tokens": usage.cached_input_tokens,
                }),
            ));
        }

        if usage.output_tokens > 0
            && usage
                .visible_output_tokens
                .saturating_add(usage.reasoning_tokens)
                > usage.output_tokens
        {
            anomalies.push(stage_anomaly(
                stage,
                AnomalyKind::UsageInvariantViolation,
                DetectorCategory::CacheUsage,
                format!(
                    "visible_output_tokens ({}) + reasoning_tokens ({}) 大于 output_tokens ({})",
                    usage.visible_output_tokens, usage.reasoning_tokens, usage.output_tokens
                ),
                serde_json::json!({
                    "reason": "output_breakdown_exceeds_output",
                    "output_tokens": usage.output_tokens,
                    "visible_output_tokens": usage.visible_output_tokens,
                    "reasoning_tokens": usage.reasoning_tokens,
                }),
            ));
        }

        if stage.session_reused == Some(true)
            && usage.input_tokens > 0
            && usage.cached_input_tokens == 0
        {
            anomalies.push(stage_anomaly(
                stage,
                AnomalyKind::CacheMissOnReuse,
                DetectorCategory::CacheUsage,
                format!(
                    "复用会话（session_reused=true）但 cached_input_tokens=0（input_tokens={}）",
                    usage.input_tokens
                ),
                serde_json::json!({
                    "input_tokens": usage.input_tokens,
                    "cached_input_tokens": usage.cached_input_tokens,
                    "session_reused": true,
                    "cache_strategy": stage.cache_strategy,
                    "compacted": stage.compacted,
                }),
            ));
        }
    }

    let mut groups: BTreeMap<_, Vec<&StageRow>> = BTreeMap::new();
    for stage in stages {
        let Some(session_id) = stage.session_id.as_deref() else {
            continue;
        };
        if stage.unattributed_base_sync() {
            continue;
        }
        groups
            .entry((
                session_id,
                &stage.backend,
                &stage.model,
                &stage.stage,
                &stage.prefix_cache_key,
            ))
            .or_default()
            .push(stage);
    }

    for group_stages in groups.values() {
        let mut prev_reused_ratio: Option<(f64, &StageRow)> = None;
        let mut prev_valid_stage: Option<(&StageRow, &Usage)> = None;

        for stage in group_stages {
            let Ok(usage) = &stage.usage else {
                continue;
            };

            // Cache ratio drop on reused sessions.
            if stage.session_reused == Some(false) {
                prev_reused_ratio = None;
            } else if stage.session_reused == Some(true) && usage.input_tokens > 0 {
                let ratio = ratio_u64(usage.cached_input_tokens, usage.input_tokens);
                if usage.cached_input_tokens > 0
                    && let Some((prev_ratio, prev_stage)) = prev_reused_ratio
                    && prev_ratio >= CACHE_RATIO_PREV_MIN
                    && ratio < prev_ratio * CACHE_RATIO_DROP_FACTOR
                {
                    anomalies.push(stage_anomaly(
                        stage,
                        AnomalyKind::CacheRatioDrop,
                        DetectorCategory::CacheUsage,
                        format!(
                            "复用会话缓存命中率骤降：从 {:.1}% 降至 {:.1}%（上一阶段 attempt={} stage_index={}）",
                            prev_ratio * 100.0,
                            ratio * 100.0,
                            prev_stage.attempt_id,
                            prev_stage.stage_index
                        ),
                        serde_json::json!({
                            "previous_ratio": prev_ratio,
                            "current_ratio": ratio,
                            "previous_attempt_id": prev_stage.attempt_id,
                            "previous_stage_index": prev_stage.stage_index,
                            "input_tokens": usage.input_tokens,
                            "cached_input_tokens": usage.cached_input_tokens,
                            "cache_strategy": stage.cache_strategy,
                            "compacted": stage.compacted,
                        }),
                    ));
                }
                prev_reused_ratio = Some((ratio, stage));
            }

            // Cumulative billing spike between consecutive stages of non-local backends.
            if stage.backend != "local"
                && let Some((prev_stage, prev_usage)) = prev_valid_stage
                && prev_usage.input_tokens > 0
            {
                let token_delta = usage.input_tokens.saturating_sub(prev_usage.input_tokens);
                let prev_bytes = prev_stage.effective_sent_bytes();
                let curr_bytes = stage.effective_sent_bytes();
                let byte_delta = curr_bytes.saturating_sub(prev_bytes);
                let input_grew_proportionally = (prev_bytes > 0
                    && curr_bytes >= prev_bytes.saturating_mul(BILLING_SPIKE_MIN_RATIO))
                    || byte_delta >= token_delta;

                if usage.input_tokens
                    > prev_usage
                        .input_tokens
                        .saturating_mul(BILLING_SPIKE_MIN_RATIO)
                    && token_delta > BILLING_SPIKE_MIN_DELTA
                    && !input_grew_proportionally
                {
                    anomalies.push(stage_anomaly(
                        stage,
                        AnomalyKind::CumulativeBillingSpike,
                        DetectorCategory::CacheUsage,
                        format!(
                            "疑似累计计费尖峰：input_tokens 从 {} 骤增至 {}（+{}），但输入字节数仅从 {} 变为 {}",
                            prev_usage.input_tokens,
                            usage.input_tokens,
                            token_delta,
                            prev_bytes,
                            curr_bytes
                        ),
                        serde_json::json!({
                            "previous_attempt_id": prev_stage.attempt_id,
                            "previous_stage_index": prev_stage.stage_index,
                            "previous_input_tokens": prev_usage.input_tokens,
                            "current_input_tokens": usage.input_tokens,
                            "token_delta": token_delta,
                            "previous_bytes": prev_bytes,
                            "current_bytes": curr_bytes,
                        }),
                    ));
                }
            }

            prev_valid_stage = Some((stage, usage));
        }
    }
}

fn detect_prompt_injection_anomalies(stages: &[StageRow], anomalies: &mut Vec<Anomaly>) {
    // Per-stage cold-start prompt bloat detection and grouping for cross-version baseline drift.
    type GroupKey<'a> = (&'a str, &'a str, &'a str);
    type VersionSamples<'a> = BTreeMap<GroupKey<'a>, BTreeMap<String, Vec<(f64, u64)>>>;
    let mut version_samples: VersionSamples<'_> = BTreeMap::new();

    for stage in stages {
        if stage.session_reused != Some(false) {
            continue;
        }
        let Some(instructions_bytes) = stage.instructions_bytes else {
            continue;
        };
        let Ok(usage) = &stage.usage else {
            continue;
        };

        let sent_bytes = instructions_bytes.saturating_add(stage.input_bytes);
        let threshold = prompt_bloat_threshold(sent_bytes);
        if usage.input_tokens > threshold {
            anomalies.push(stage_anomaly(
                stage,
                AnomalyKind::PromptBloat,
                DetectorCategory::PromptInjection,
                format!(
                    "冷启动输入 token 异常膨胀：input_tokens={} > 阈值 {}（instructions_bytes={} + input_bytes={} = {} 字节）",
                    usage.input_tokens,
                    threshold,
                    instructions_bytes,
                    stage.input_bytes,
                    sent_bytes
                ),
                serde_json::json!({
                    "input_tokens": usage.input_tokens,
                    "instructions_bytes": instructions_bytes,
                    "input_bytes": stage.input_bytes,
                    "sent_bytes": sent_bytes,
                    "threshold": threshold,
                }),
            ));
        }

        if sent_bytes > 0
            && let Some(version) = stage.normalized_cli_version()
        {
            let ratio = ratio_u64(usage.input_tokens, sent_bytes);
            version_samples
                .entry((&stage.backend, &stage.model, &stage.stage))
                .or_default()
                .entry(version)
                .or_default()
                .push((ratio, usage.input_tokens));
        }
    }

    for ((backend, model, stage_name), by_version) in version_samples {
        if by_version.len() < 2 {
            continue;
        }
        let mut versions: Vec<(Option<SemVer>, String, f64, f64, usize)> = by_version
            .into_iter()
            .map(|(ver, samples)| {
                let mut ratios: Vec<f64> = samples.iter().map(|(r, _)| *r).collect();
                let mut tokens: Vec<f64> = samples.iter().map(|(_, t)| u64_to_f64(*t)).collect();
                let median_ratio = median_f64(&mut ratios);
                let median_tokens = median_f64(&mut tokens);
                let parsed = parse_cli_version(&ver);
                (parsed, ver, median_ratio, median_tokens, samples.len())
            })
            .collect();

        versions.sort_by(|a, b| match (a.0, b.0) {
            (Some(va), Some(vb)) => va.cmp(&vb).then_with(|| a.1.cmp(&b.1)),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => a.1.cmp(&b.1),
        });

        let (_, ref base_version, base_ratio, base_tokens, base_count) = versions[0];
        if base_ratio <= 0.0 {
            continue;
        }

        for (_, ver, ver_ratio, ver_tokens, ver_count) in &versions[1..] {
            if *ver_ratio > base_ratio * BASELINE_DRIFT_RATIO_FACTOR
                && *ver_tokens > base_tokens + BASELINE_DRIFT_EXTRA_TOKENS
            {
                let extra_tokens = *ver_tokens - base_tokens;
                let ratio_increase_pct = ((*ver_ratio / base_ratio) - 1.0) * 100.0;
                anomalies.push(Anomaly {
                    kind: AnomalyKind::VersionBaselineDrift,
                    detector: DetectorCategory::PromptInjection,
                    backend: backend.to_owned(),
                    model: Some(model.to_owned()),
                    stage: Some(stage_name.to_owned()),
                    session_id: None,
                    attempt_id: None,
                    stage_index: None,
                    cli_version: Some(ver.clone()),
                    scope_key: None,
                    cache_strategy: None,
                    compacted: None,
                    created_at: None,
                    message: format!(
                        "跨 CLI 版本冷启动基线漂移：版本 {ver} 的中位 token/字节比 ({ver_ratio:.2}) 较基线版本 {base_version} ({base_ratio:.2}) 上升 {ratio_increase_pct:.1}%（中位输入 token 增加 {extra_tokens:.0}）"
                    ),
                    details: serde_json::json!({
                        "baseline_version": base_version,
                        "baseline_median_ratio": base_ratio,
                        "baseline_median_input_tokens": base_tokens,
                        "baseline_samples": base_count,
                        "current_version": ver,
                        "current_median_ratio": ver_ratio,
                        "current_median_input_tokens": ver_tokens,
                        "current_samples": ver_count,
                    }),
                });
            }
        }
    }
}

fn detect_cli_version_anomalies(stages: &[StageRow], anomalies: &mut Vec<Anomaly>) {
    for stage in stages {
        if !is_cli_backend(&stage.backend) {
            continue;
        }
        let normalized = stage.normalized_cli_version();
        let is_missing = normalized
            .as_deref()
            .is_none_or(|ver| ver.eq_ignore_ascii_case("unknown"));

        if is_missing {
            anomalies.push(stage_anomaly(
                stage,
                AnomalyKind::MissingCliVersion,
                DetectorCategory::CliVersion,
                format!(
                    "CLI 后端 {} 缺少有效 cli_version（当前值={}）",
                    stage.backend,
                    normalized.as_deref().unwrap_or("<NULL>")
                ),
                serde_json::json!({
                    "cli_version": normalized,
                    "status": "missing",
                }),
            ));
            continue;
        }

        let raw_version = normalized.as_deref().unwrap_or_default();
        if parse_cli_version(raw_version).is_none() {
            anomalies.push(stage_anomaly(
                stage,
                AnomalyKind::MissingCliVersion,
                DetectorCategory::CliVersion,
                format!(
                    "CLI 后端 {} 记录了无法解析的 cli_version：{raw_version:?}",
                    stage.backend
                ),
                serde_json::json!({
                    "cli_version": raw_version,
                    "status": "unparseable",
                }),
            ));
        }
    }
}

fn detect_session_stability_anomalies(
    stages: &[StageRow],
    conversations: &[ConversationRow],
    anomalies: &mut Vec<Anomaly>,
) {
    let mut cli_groups: BTreeMap<(&str, &str, &str, &str), Vec<&StageRow>> = BTreeMap::new();
    for stage in stages {
        if let Some(previous) = &stage.previous_base_attempt {
            anomalies.push(stage_anomaly(
                stage,
                AnomalyKind::EphemeralBaseColdRebuild,
                DetectorCategory::SessionStability,
                format!("同一共享基线再次冷建，上一次同步 attempt={previous}"),
                serde_json::json!({ "previous_attempt_id": previous }),
            ));
        }
        if stage.stage == "ephemeral_base_sync" || !is_cli_backend(&stage.backend) {
            continue;
        }
        let Some(session_id) = stage.session_id.as_deref() else {
            continue;
        };
        cli_groups
            .entry((session_id, &stage.backend, &stage.model, &stage.stage))
            .or_default()
            .push(stage);
    }

    for group_stages in cli_groups.values() {
        let mut run: Vec<&StageRow> = Vec::new();
        for stage in group_stages {
            if stage.session_reused == Some(false) && stage.compacted != Some(true) {
                run.push(stage);
            } else {
                flush_cold_start_run(&run, anomalies);
                run.clear();
            }
        }
        flush_cold_start_run(&run, anomalies);
    }

    for conv in conversations {
        if UNSETTLED_CONVERSATION_STATES.contains(&conv.state.as_str())
            && matches!(
                conv.attempt_status.as_deref(),
                Some("completed" | "duplicate" | "cancelled" | "failed")
            )
        {
            anomalies.push(Anomaly {
                kind: AnomalyKind::ConversationStuckState,
                detector: DetectorCategory::SessionStability,
                backend: conv.backend.clone(),
                model: Some(conv.model.clone()),
                stage: Some(conv.lane.clone()),
                session_id: Some(conv.session_id.clone()),
                attempt_id: conv.attempt_id.clone(),
                stage_index: None,
                cli_version: None,
                scope_key: Some(conv.scope_key.clone()),
                cache_strategy: None,
                compacted: None,
                created_at: Some(conv.updated_at),
                message: format!(
                    "backend_conversations 处于停滞状态 state={}（scope_key={}，lane={}）",
                    conv.state, conv.scope_key, conv.lane
                ),
                details: serde_json::json!({
                    "scope_key": conv.scope_key,
                    "lane": conv.lane,
                    "state": conv.state,
                    "attempt_id": conv.attempt_id,
                    "updated_at": conv.updated_at,
                }),
            });
        }
    }
}

fn detect_context_window_anomalies(stages: &[StageRow], anomalies: &mut Vec<Anomaly>) {
    for stage in stages {
        let Some(details) = &stage.context_diagnostic else {
            continue;
        };
        if details["replayed"] == true || details["recorded_attempt"].is_string() {
            continue;
        }
        let (kind, message) = match stage.stage.as_str() {
            "context_warning" => (
                AnomalyKind::ContextWindowNearLimit,
                "单步实测输入已达到配置告警线",
            ),
            "context_limit_exceeded" => (AnomalyKind::ContextWindowExceeded, "模型上下文超限"),
            _ => continue,
        };
        let mut anomaly = stage_anomaly(
            stage,
            kind,
            DetectorCategory::ContextWindow,
            details["detail"].as_str().unwrap_or(message).into(),
            details.clone(),
        );
        if let Some(backend) = details["backend"].as_str() {
            anomaly.backend = backend.into();
        }
        anomaly.model = details["model"].as_str().map(str::to_owned);
        anomaly.stage = details["stage"]
            .as_str()
            .or_else(|| details["lane"].as_str())
            .map(str::to_owned);
        anomalies.push(anomaly);
    }
}

fn audit_compaction_estimator(
    stages: &[StageRow],
    anomalies: &mut Vec<Anomaly>,
) -> Vec<CompactionEstimatorAudit> {
    let mut ratios_by_backend: BTreeMap<&str, Vec<f64>> = BTreeMap::new();
    for stage in stages {
        if stage.backend == "local"
            || matches!(
                stage.stage.as_str(),
                "history_prewarm" | "ephemeral_base_sync"
            )
            || stage.session_reused != Some(false)
            || !stage.has_input
        {
            continue;
        }
        let (Some(instructions_bytes), Some(physical_input_tokens)) =
            (stage.instructions_bytes, stage.physical_input_tokens)
        else {
            continue;
        };
        let total_bytes = instructions_bytes.saturating_add(stage.input_bytes);
        if total_bytes < COMPACTION_ESTIMATOR_MIN_BYTES {
            continue;
        }
        ratios_by_backend
            .entry(stage.backend.as_str())
            .or_default()
            .push(ratio_u64(physical_input_tokens, total_bytes));
    }

    let bytes_per_token = nekos_inference::COMPACTION_DELTA_BYTES_PER_TOKEN;
    let expected_tokens_per_byte = 1.0 / u64_to_f64(bytes_per_token);
    let mut audits = Vec::with_capacity(ratios_by_backend.len());
    for (backend, mut ratios) in ratios_by_backend {
        let samples = ratios.len();
        let median_tokens_per_byte = median_f64(&mut ratios);
        let relative_error =
            (median_tokens_per_byte - expected_tokens_per_byte).abs() / expected_tokens_per_byte;
        let relative_error_percent = relative_error * 100.0;
        let drifted = samples >= COMPACTION_ESTIMATOR_MIN_SAMPLES
            && relative_error > COMPACTION_ESTIMATOR_MAX_RELATIVE_ERROR;

        if drifted {
            let direction = if median_tokens_per_byte > expected_tokens_per_byte {
                "偏高"
            } else {
                "偏低"
            };
            anomalies.push(Anomaly {
                kind: AnomalyKind::CompactionEstimatorDrift,
                detector: DetectorCategory::ContextWindow,
                backend: backend.to_owned(),
                model: None,
                stage: None,
                session_id: None,
                attempt_id: None,
                stage_index: None,
                cli_version: None,
                scope_key: None,
                cache_strategy: None,
                compacted: None,
                created_at: None,
                message: format!(
                    "后端 {backend} 压缩增量估算系数偏差过大：实测冷启动中位数 {median_tokens_per_byte:.3} tok/B vs 预期 1/{bytes_per_token} ({expected_tokens_per_byte:.3} tok/B)，{direction} {relative_error_percent:.1}%（样本={samples}，阈值 ±{:.0}%）；请核查 COMPACTION_DELTA_BYTES_PER_TOKEN 或后端编码变化",
                    COMPACTION_ESTIMATOR_MAX_RELATIVE_ERROR * 100.0
                ),
                details: serde_json::json!({
                    "backend": backend,
                    "samples": samples,
                    "median_tokens_per_byte": median_tokens_per_byte,
                    "expected_tokens_per_byte": expected_tokens_per_byte,
                    "expected_bytes_per_token": bytes_per_token,
                    "relative_error_percent": relative_error_percent,
                    "max_relative_error_percent": COMPACTION_ESTIMATOR_MAX_RELATIVE_ERROR * 100.0,
                    "min_sample_bytes": COMPACTION_ESTIMATOR_MIN_BYTES,
                }),
            });
        }

        audits.push(CompactionEstimatorAudit {
            backend: backend.to_owned(),
            samples,
            median_tokens_per_byte,
            expected_tokens_per_byte,
            relative_error_percent,
            drifted,
        });
    }
    audits
}

fn flush_cold_start_run(run: &[&StageRow], anomalies: &mut Vec<Anomaly>) {
    if run.len() < COLD_START_CHURN_THRESHOLD {
        return;
    }
    let last = run[run.len() - 1];
    let attempt_ids: Vec<&str> = run.iter().map(|s| s.attempt_id.as_str()).collect();
    anomalies.push(stage_anomaly(
        last,
        AnomalyKind::SessionColdStartChurn,
        DetectorCategory::SessionStability,
        format!(
            "同一会话/阶段连续 {} 次冷启动（session_reused=false），疑似会话频繁重建",
            run.len()
        ),
        serde_json::json!({
            "consecutive_cold_starts": run.len(),
            "attempt_ids": attempt_ids,
        }),
    ));
}

fn build_cli_version_summary(stages: &[StageRow], anomalies: &[Anomaly]) -> Vec<CliVersionSummary> {
    let mut stage_counts: BTreeMap<(String, Option<String>), usize> = BTreeMap::new();
    for stage in stages {
        *stage_counts
            .entry((stage.backend.clone(), stage.normalized_cli_version()))
            .or_insert(0) += 1;
    }

    let mut anomaly_counts: BTreeMap<(String, Option<String>), usize> = BTreeMap::new();
    for anomaly in anomalies {
        if matches!(
            anomaly.kind,
            AnomalyKind::ConversationStuckState | AnomalyKind::CompactionEstimatorDrift
        ) {
            continue;
        }
        *anomaly_counts
            .entry((anomaly.backend.clone(), anomaly.cli_version.clone()))
            .or_insert(0) += 1;
    }

    stage_counts
        .into_iter()
        .map(|((backend, cli_version), stage_count)| {
            let status = if is_cli_backend(&backend) {
                match cli_version.as_deref() {
                    None => CliVersionRecordStatus::Missing,
                    Some(ver) if ver.eq_ignore_ascii_case("unknown") => {
                        CliVersionRecordStatus::Missing
                    }
                    Some(ver) if parse_cli_version(ver).is_some() => {
                        CliVersionRecordStatus::Recorded
                    }
                    Some(_) => CliVersionRecordStatus::Unparseable,
                }
            } else {
                CliVersionRecordStatus::NotApplicable
            };
            let anomaly_count = anomaly_counts
                .get(&(backend.clone(), cli_version.clone()))
                .copied()
                .unwrap_or(0);
            CliVersionSummary {
                backend,
                cli_version,
                stage_count,
                status,
                anomaly_count,
            }
        })
        .collect()
}

fn build_cache_strategy_summary(stages: &[StageRow]) -> Vec<CacheStrategySummary> {
    let mut counts: BTreeMap<(String, Option<String>), (usize, usize, usize)> = BTreeMap::new();
    for stage in stages {
        if stage.backend == "local" {
            continue;
        }
        let entry = counts
            .entry((stage.backend.clone(), stage.cache_strategy.clone()))
            .or_insert((0, 0, 0));
        entry.0 += 1;
        if stage.session_reused == Some(true) {
            entry.1 += 1;
        }
        if stage.compacted == Some(true) {
            entry.2 += 1;
        }
    }
    counts
        .into_iter()
        .map(
            |((backend, cache_strategy), (stage_count, reused_count, compacted_count))| {
                CacheStrategySummary {
                    backend,
                    cache_strategy,
                    stage_count,
                    reused_count,
                    compacted_count,
                }
            },
        )
        .collect()
}

/// Render a high-signal Chinese text audit report.
pub fn render_chinese_report(report: &AuditReport) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "=== NEKOS SQLite 数据库离线审计报告 ===");
    let _ = writeln!(out, "数据库路径: {}", report.db_path);
    if report.audit_columns_present {
        let _ = writeln!(out, "Schema 版本: v{}", report.schema_version);
    } else if report.missing_audit_columns.is_empty() {
        let _ = writeln!(
            out,
            "Schema 版本: v{}（未检测到 generation_stages 表）",
            report.schema_version
        );
    } else {
        let _ = writeln!(
            out,
            "Schema 版本: v{}（缺少审计列: {}，相关字段按 NULL 处理）",
            report.schema_version,
            report.missing_audit_columns.join(", ")
        );
    }

    let mut active_filters = Vec::new();
    if let Some(backend) = &report.filters.backend {
        active_filters.push(format!("backend={backend}"));
    }
    if let Some(session) = &report.filters.session {
        active_filters.push(format!("session={session}"));
    }
    if let Some(since) = report.filters.since {
        let raw = report
            .filters
            .since_raw
            .as_deref()
            .map_or_else(|| since.to_string(), str::to_owned);
        active_filters.push(format!("since={raw} ({since})"));
    }
    if !active_filters.is_empty() {
        let _ = writeln!(out, "过滤条件: {}", active_filters.join(", "));
    }

    let _ = writeln!(
        out,
        "扫描统计: 阶段记录={}，后端会话记录={}，发现异常={}",
        report.scanned_stages,
        report.scanned_conversations,
        report.anomalies.len()
    );

    if report.unattributed_base_syncs > 0 {
        let _ = writeln!(
            out,
            "有 {} 条基线同步缺少历史基线键，无法判断是否重复冷建。",
            report.unattributed_base_syncs
        );
    }

    let _ = writeln!(out, "\n--- 后端与 CLI 版本摘要 ---");
    if report.cli_version_summary.is_empty() {
        let _ = writeln!(out, "（无匹配的阶段记录）");
    } else {
        for item in &report.cli_version_summary {
            let version = item.cli_version.as_deref().unwrap_or("<NULL>");
            let _ = writeln!(
                out,
                "- backend={} | cli_version={} | 阶段数={} | 状态={} | 关联异常={}",
                item.backend,
                version,
                item.stage_count,
                item.status.chinese_label(),
                item.anomaly_count
            );
        }
    }

    if !report.cache_strategy_summary.is_empty() {
        let _ = writeln!(out, "\n--- 缓存策略与压缩摘要 ---");
        for item in &report.cache_strategy_summary {
            let strategy = item.cache_strategy.as_deref().unwrap_or("<NULL>");
            let _ = writeln!(
                out,
                "- backend={} | cache_strategy={} | 阶段数={} | 复用={} | 触发压缩={}",
                item.backend,
                strategy,
                item.stage_count,
                item.reused_count,
                item.compacted_count
            );
        }
    }

    if !report.compaction_estimator_audit.is_empty() {
        let bytes_per_token = nekos_inference::COMPACTION_DELTA_BYTES_PER_TOKEN;
        let _ = writeln!(
            out,
            "\n--- 压缩估算系数审计（delta_bytes / {bytes_per_token}）---"
        );
        for item in &report.compaction_estimator_audit {
            let status = if item.drifted {
                "偏差过大"
            } else if item.samples < COMPACTION_ESTIMATOR_MIN_SAMPLES {
                "样本不足"
            } else {
                "正常"
            };
            let _ = writeln!(
                out,
                "- backend={} | 样本={} | 实测中位数={:.3} tok/B | 预期=1/{} ({:.3} tok/B) | 相对误差={:.1}% | 状态={}",
                item.backend,
                item.samples,
                item.median_tokens_per_byte,
                bytes_per_token,
                item.expected_tokens_per_byte,
                item.relative_error_percent,
                status
            );
        }
    }

    let _ = writeln!(out, "\n--- 异常明细 ---");
    if report.anomalies.is_empty() {
        let _ = writeln!(out, "未发现异常。");
        return out;
    }

    for category in DetectorCategory::ALL {
        let items: Vec<&Anomaly> = report
            .anomalies
            .iter()
            .filter(|a| a.detector == category)
            .collect();
        if items.is_empty() {
            continue;
        }
        let _ = writeln!(
            out,
            "\n[{}]（{} 项）",
            category.chinese_label(),
            items.len()
        );
        for anomaly in items {
            let mut loc = Vec::new();
            loc.push(format!("backend={}", anomaly.backend));
            if let Some(model) = &anomaly.model {
                loc.push(format!("model={model}"));
            }
            if let Some(stage) = &anomaly.stage {
                loc.push(format!("stage={stage}"));
            }
            if let Some(session_id) = &anomaly.session_id {
                loc.push(format!("session={session_id}"));
            }
            if let Some(attempt_id) = &anomaly.attempt_id {
                if let Some(stage_index) = anomaly.stage_index {
                    loc.push(format!("attempt={attempt_id}#{stage_index}"));
                } else {
                    loc.push(format!("attempt={attempt_id}"));
                }
            }
            if let Some(scope_key) = &anomaly.scope_key {
                loc.push(format!("prefix_cache_key={scope_key}"));
            }
            if let Some(strategy) = &anomaly.cache_strategy {
                loc.push(format!("cache_strategy={strategy}"));
            }
            if let Some(compacted) = anomaly.compacted {
                loc.push(format!("compacted={compacted}"));
            }
            let _ = writeln!(
                out,
                "  - [{}] ({}) {}",
                anomaly.kind.as_str(),
                loc.join(", "),
                anomaly.message
            );
        }
    }

    out
}

#[allow(clippy::cast_precision_loss)]
fn u64_to_f64(value: u64) -> f64 {
    value as f64
}

fn ratio_u64(numerator: u64, denominator: u64) -> f64 {
    if denominator == 0 {
        0.0
    } else {
        u64_to_f64(numerator) / u64_to_f64(denominator)
    }
}

#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
fn prompt_bloat_threshold(sent_bytes: u64) -> u64 {
    ((sent_bytes as f64) * PROMPT_BLOAT_BYTE_MULTIPLIER) as u64 + PROMPT_BLOAT_EXTRA_TOKENS
}

fn median_f64(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    let mid = values.len() / 2;
    if values.len() % 2 == 1 {
        values[mid]
    } else {
        f64::midpoint(values[mid - 1], values[mid])
    }
}

const TURN_INPUT_BLOAT_BYTES: usize = 40_000;
const WORLD_FIELD_BLOAT_BYTES: usize = 25_000;

#[derive(Debug, Clone, Default)]
pub struct TurnProfileQuery {
    pub session: Option<String>,
    pub turn: Option<i64>,
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TurnStageProfile {
    pub stage_index: i64,
    pub stage: String,
    pub backend: String,
    pub model: String,
    pub duration_ms: i64,
    pub input_bytes: usize,
    pub input_tokens: u64,
    pub cached_input_tokens: u64,
    pub output_tokens: u64,
    pub physical_input_tokens: Option<u64>,
    pub context_window: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_strategy: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix_cache_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compacted: Option<bool>,
    pub sections: Vec<String>,
    pub has_world: bool,
    pub has_background_actors: bool,
    pub has_visible_changes: bool,
    pub visible_changes_non_empty: bool,
    pub has_proposal_catalog: bool,
    pub world_json_bytes: usize,
    pub world_field_bytes: BTreeMap<String, usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TurnInputWarning {
    pub stage: String,
    pub kind: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TurnInputProfile {
    pub db_path: String,
    pub session_id: String,
    pub attempt_id: String,
    pub turn_sequence: Option<i64>,
    pub stages: Vec<TurnStageProfile>,
    pub warnings: Vec<TurnInputWarning>,
}

pub fn profile_turn_inputs(
    db_path: &Path,
    query: &TurnProfileQuery,
) -> Result<TurnInputProfile, String> {
    if !db_path.exists() {
        return Err(format!("数据库文件不存在: {}", db_path.display()));
    }
    let conn = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|err| format!("无法以只读方式打开数据库 {}: {err}", db_path.display()))?;

    let stage_columns = table_columns(&conn, "generation_stages")?;
    if !stage_columns.contains("input") {
        return Err("generation_stages 表缺少 input 列，无法分析单轮输入视野".into());
    }
    if !table_exists(&conn, "generation_attempts")? {
        return Err("数据库中不存在 generation_attempts 表".into());
    }
    let has_turns = table_exists(&conn, "turns")?;

    let (attempt_id, session_id, turn_sequence): (String, String, Option<i64>) = if has_turns {
        let mut sql = String::from(
            "SELECT ga.id, ga.session_id, t.turn_sequence
             FROM generation_attempts ga
             JOIN turns t ON t.id = ga.linked_turn_id
             WHERE ga.kind = 'turn' AND ga.status = 'completed'",
        );
        let mut params: Vec<Value> = Vec::new();
        if let Some(session) = &query.session {
            sql.push_str(" AND ga.session_id = ?");
            params.push(Value::Text(session.clone()));
        }
        if let Some(turn) = query.turn {
            sql.push_str(" AND t.turn_sequence = ?");
            params.push(Value::Integer(turn));
        }
        sql.push_str(if query.session.is_some() {
            " ORDER BY t.turn_sequence DESC, ga.created_at DESC, ga.id DESC LIMIT 1"
        } else {
            " ORDER BY ga.created_at DESC, t.turn_sequence DESC, ga.id DESC LIMIT 1"
        });
        conn.query_row(&sql, rusqlite::params_from_iter(params), |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .map_err(|err| format!("未找到匹配的已完成 turn attempt: {err}"))?
    } else {
        let mut sql = String::from(
            "SELECT ga.id, ga.session_id
             FROM generation_attempts ga
             WHERE ga.status = 'completed'",
        );
        let mut params: Vec<Value> = Vec::new();
        if let Some(session) = &query.session {
            sql.push_str(" AND ga.session_id = ?");
            params.push(Value::Text(session.clone()));
        }
        sql.push_str(" ORDER BY ga.created_at DESC, ga.id DESC LIMIT 1");
        let (aid, sid): (String, String) = conn
            .query_row(&sql, rusqlite::params_from_iter(params), |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .map_err(|err| format!("未找到匹配的已完成 attempt: {err}"))?;
        (aid, sid, None)
    };

    let physical_expr = if stage_columns.contains("physical_input_tokens") {
        "physical_input_tokens"
    } else {
        "NULL"
    };
    let window_expr = if stage_columns.contains("context_window") {
        "context_window"
    } else {
        "NULL"
    };
    let cache_strategy_expr = if stage_columns.contains("cache_strategy") {
        "cache_strategy"
    } else {
        "NULL"
    };
    let prefix_key_expr = if stage_columns.contains("prefix_cache_key") {
        "prefix_cache_key"
    } else if stage_columns.contains("ephemeral_base_key") {
        "ephemeral_base_key"
    } else {
        "NULL"
    };
    let compacted_expr = if stage_columns.contains("compacted") {
        "compacted"
    } else {
        "NULL"
    };
    let query_sql = format!(
        "SELECT stage_index, stage, backend, model, duration_ms, input, usage_json, \
         {physical_expr}, {window_expr}, {cache_strategy_expr}, {prefix_key_expr}, {compacted_expr} \
         FROM generation_stages \
         WHERE attempt_id = ?1 \
         ORDER BY stage_index ASC"
    );
    let mut stmt = conn
        .prepare(&query_sql)
        .map_err(|err| format!("查询 generation_stages 失败: {err}"))?;

    let rows = stmt
        .query_map([&attempt_id], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, Option<i64>>(7)?,
                row.get::<_, Option<i64>>(8)?,
                row.get::<_, Option<String>>(9)?,
                row.get::<_, Option<String>>(10)?,
                row.get::<_, Option<i64>>(11)?,
            ))
        })
        .map_err(|err| format!("读取 generation_stages 失败: {err}"))?;

    let mut stages = Vec::new();
    for row in rows {
        let (
            stage_index,
            stage,
            backend,
            model,
            duration_ms,
            input,
            usage_json,
            physical_raw,
            window_raw,
            cache_strategy,
            prefix_cache_key,
            compacted_raw,
        ) = row.map_err(|err| format!("解析阶段记录失败: {err}"))?;
        let Some(input_text) = input.filter(|s| !s.is_empty()) else {
            continue;
        };
        let usage: Option<Usage> = serde_json::from_str(&usage_json).ok();
        let physical_input_tokens = physical_raw.and_then(|v| u64::try_from(v).ok());
        let context_window = window_raw.and_then(|v| u64::try_from(v).ok());
        let compacted = match compacted_raw {
            Some(0) => Some(false),
            Some(1) => Some(true),
            _ => None,
        };
        stages.push(inspect_stage_input(
            stage_index,
            stage,
            backend,
            model,
            duration_ms,
            &input_text,
            usage.as_ref(),
            physical_input_tokens,
            context_window,
            cache_strategy,
            prefix_cache_key,
            compacted,
        ));
    }

    let warnings = detect_turn_input_warnings(&stages);
    Ok(TurnInputProfile {
        db_path: db_path.display().to_string(),
        session_id,
        attempt_id,
        turn_sequence,
        stages,
        warnings,
    })
}

#[allow(clippy::too_many_arguments)]
fn inspect_stage_input(
    stage_index: i64,
    stage: String,
    backend: String,
    model: String,
    duration_ms: i64,
    input: &str,
    usage: Option<&Usage>,
    physical_input_tokens: Option<u64>,
    context_window: Option<u64>,
    cache_strategy: Option<String>,
    prefix_cache_key: Option<String>,
    compacted: Option<bool>,
) -> TurnStageProfile {
    let sections: Vec<String> = input
        .lines()
        .filter_map(|line| line.strip_prefix("## "))
        .map(|h| h.chars().take(28).collect())
        .collect();
    let has_proposal_catalog = input.contains("## 创作提案审查引用与否决反馈");
    let world_json_str = extract_world_json(input);
    let mut world_json_bytes = 0;
    let mut world_field_bytes = BTreeMap::new();
    let mut has_background_actors = false;
    let mut has_visible_changes = false;
    let mut visible_changes_non_empty = false;

    if let Some(raw_json) = world_json_str {
        world_json_bytes = raw_json.len();
        if let Ok(serde_json::Value::Object(map)) =
            serde_json::from_str::<serde_json::Value>(raw_json)
        {
            for (k, v) in &map {
                let len = serde_json::to_string(v).map_or(0, |s| s.len());
                world_field_bytes.insert(k.clone(), len);
            }
            if let Some(bg) = map.get("background").and_then(serde_json::Value::as_object)
                && bg.contains_key("actors")
            {
                has_background_actors = true;
            }
            if let Some(vc) = map.get("visible_changes") {
                has_visible_changes = true;
                visible_changes_non_empty = vc.as_array().is_some_and(|arr| !arr.is_empty());
            }
            if let Some(creative) = map
                .get("drama")
                .and_then(|d| d.get("creative"))
                .and_then(serde_json::Value::as_object)
            {
                for sub in ["events", "hooks"] {
                    if let Some(v) = creative.get(sub) {
                        let len = serde_json::to_string(v).map_or(0, |s| s.len());
                        world_field_bytes.insert(format!("drama.creative.{sub}"), len);
                    }
                }
            }
        }
    }

    TurnStageProfile {
        stage_index,
        stage,
        backend,
        model,
        duration_ms,
        input_bytes: input.len(),
        input_tokens: usage.map_or(0, |u| u.input_tokens),
        cached_input_tokens: usage.map_or(0, |u| u.cached_input_tokens),
        output_tokens: usage.map_or(0, |u| u.output_tokens),
        physical_input_tokens,
        context_window,
        cache_strategy,
        prefix_cache_key,
        compacted,
        sections,
        has_world: world_json_bytes > 0,
        has_background_actors,
        has_visible_changes,
        visible_changes_non_empty,
        has_proposal_catalog,
        world_json_bytes,
        world_field_bytes,
    }
}

fn extract_world_json(input: &str) -> Option<&str> {
    let mut lines = input.lines();
    while let Some(line) = lines.next() {
        if (line.starts_with("## 世界状态") || line.starts_with("## 后台已发生的可感知变化"))
            && let Some(next) = lines.next()
            && next.trim_start().starts_with('{')
        {
            return Some(next.trim());
        }
    }
    None
}

fn detect_turn_input_warnings(stages: &[TurnStageProfile]) -> Vec<TurnInputWarning> {
    let mut warnings = Vec::new();
    let writer_has_visible = stages
        .iter()
        .any(|s| s.stage == "writer_draft" && s.visible_changes_non_empty);

    for s in stages {
        if s.input_bytes > TURN_INPUT_BLOAT_BYTES {
            warnings.push(TurnInputWarning {
                stage: s.stage.clone(),
                kind: "dynamic_input_bloat".into(),
                message: format!(
                    "动态输入偏大（{} bytes > {} bytes，input_tokens={}，cached={}）",
                    s.input_bytes, TURN_INPUT_BLOAT_BYTES, s.input_tokens, s.cached_input_tokens
                ),
            });
        }
        for (field, &bytes) in &s.world_field_bytes {
            if bytes > WORLD_FIELD_BLOAT_BYTES && field != "drama" {
                warnings.push(TurnInputWarning {
                    stage: s.stage.clone(),
                    kind: "world_field_bloat".into(),
                    message: format!(
                        "世界状态字段 `{field}` 体积膨胀（{bytes} bytes > {WORLD_FIELD_BLOAT_BYTES} bytes）"
                    ),
                });
            }
        }
        if writer_has_visible && s.has_world && s.has_background_actors && !s.has_visible_changes {
            warnings.push(TurnInputWarning {
                stage: s.stage.clone(),
                kind: "visible_changes_asymmetry".into(),
                message: "writer_draft 收到了非空 visible_changes，但该审校世界状态缺少 visible_changes 字段".into(),
            });
        }
    }
    warnings
}

#[allow(clippy::cast_precision_loss)]
pub fn render_turn_profile_report(profile: &TurnInputProfile) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "=== NEKOS 单轮组件视野与输入体积剖面 ===");
    let _ = writeln!(out, "数据库路径: {}", profile.db_path);
    let turn_label = profile
        .turn_sequence
        .map_or_else(|| "未知".to_owned(), |t| format!("T{t}"));
    let _ = writeln!(
        out,
        "会话: {} | 回合: {} | Attempt: {}",
        profile.session_id, turn_label, profile.attempt_id
    );
    let _ = writeln!(out, "\n--- 各阶段动态输入与世界视野 ---");
    for s in &profile.stages {
        let mut flags = Vec::new();
        if s.has_world {
            flags.push(format!("world={}B", s.world_json_bytes));
        }
        if s.has_background_actors {
            flags.push("bg_actors".into());
        }
        if s.has_visible_changes {
            flags.push(if s.visible_changes_non_empty {
                "visible(非空)".into()
            } else {
                "visible(空)".into()
            });
        }
        if s.has_proposal_catalog {
            flags.push("proposal_catalog".into());
        }
        if let (Some(tokens), Some(window)) = (s.physical_input_tokens, s.context_window)
            && window > 0
        {
            flags.push(format!(
                "ctx={tokens}/{window}({:.1}%)",
                ratio_u64(tokens, window) * 100.0
            ));
        }
        if let Some(strategy) = &s.cache_strategy {
            flags.push(format!("cache={strategy}"));
        }
        if s.compacted == Some(true) {
            flags.push("compacted".into());
        }
        let flag_str = if flags.is_empty() {
            "-".to_owned()
        } else {
            flags.join(", ")
        };
        let _ = writeln!(
            out,
            "- {:36} | {:6}B | in={:6} (cached={:5}) | out={:4} | {:5.1}s | {}",
            s.stage,
            s.input_bytes,
            s.input_tokens,
            s.cached_input_tokens,
            s.output_tokens,
            s.duration_ms as f64 / 1000.0,
            flag_str
        );
        if s.world_json_bytes > 0 {
            let mut top: Vec<(&String, &usize)> = s
                .world_field_bytes
                .iter()
                .filter(|(k, _)| *k != "drama")
                .collect();
            top.sort_by(|a, b| b.1.cmp(a.1));
            let preview: Vec<String> = top
                .into_iter()
                .take(4)
                .map(|(k, v)| format!("{k}={v}B"))
                .collect();
            if !preview.is_empty() {
                let _ = writeln!(out, "    主要世界字段: {}", preview.join(", "));
            }
        }
    }

    let _ = writeln!(
        out,
        "\n--- 视野与体积告警（{} 项）---",
        profile.warnings.len()
    );
    if profile.warnings.is_empty() {
        let _ = writeln!(out, "未发现异常。");
    } else {
        for w in &profile.warnings {
            let _ = writeln!(out, "  - [{}] stage={}: {}", w.kind, w.stage, w.message);
        }
    }
    out
}
