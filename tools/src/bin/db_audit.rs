//! Offline read-only SQLite database audit CLI for NEKOS.

use clap::Parser;
use nekos_tools::db_audit::{
    AuditFilters, TurnProfileQuery, audit_database, parse_since_timestamp, profile_turn_inputs,
    render_chinese_report, render_turn_profile_report,
};
use std::io::{self, Write as _};
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[command(name = "db_audit")]
#[command(about = "Standalone offline read-only SQLite database audit tool for NEKOS")]
struct Cli {
    /// Path to the NEKOS SQLite database file (opened strictly read-only)
    #[arg(long)]
    db: PathBuf,

    /// Output structured JSON report to stdout instead of Chinese text report
    #[arg(long)]
    json: bool,

    /// Filter audited rows by backend name
    #[arg(long)]
    backend: Option<String>,

    /// Filter audited rows by session ID
    #[arg(long)]
    session: Option<String>,

    /// Filter audited rows by `created_at`/`updated_at` >= timestamp (Unix seconds, RFC3339, or YYYY-MM-DD)
    #[arg(long)]
    since: Option<String>,

    /// Inspect per-stage dynamic input sizes and world projection visibility for a completed turn
    #[arg(long)]
    turn_inputs: bool,

    /// Specific turn sequence to inspect with `--turn-inputs` (defaults to latest completed turn)
    #[arg(long)]
    turn: Option<i64>,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(&cli) {
        Ok(0) => ExitCode::SUCCESS,
        Ok(_) => ExitCode::from(1),
        Err(err) => {
            let _ = writeln!(io::stderr(), "错误: {err}");
            ExitCode::from(2)
        }
    }
}

fn run(cli: &Cli) -> Result<usize, String> {
    let mut stdout = io::stdout().lock();
    if cli.turn_inputs {
        let profile = profile_turn_inputs(
            &cli.db,
            &TurnProfileQuery {
                session: cli.session.clone(),
                turn: cli.turn,
            },
        )?;
        let warning_count = profile.warnings.len();
        if cli.json {
            serde_json::to_writer_pretty(&mut stdout, &profile)
                .map_err(|err| format!("序列化 JSON 报告失败: {err}"))?;
            writeln!(stdout).map_err(|err| format!("写入 stdout 失败: {err}"))?;
        } else {
            let rendered = render_turn_profile_report(&profile);
            stdout
                .write_all(rendered.as_bytes())
                .map_err(|err| format!("写入 stdout 失败: {err}"))?;
        }
        return Ok(warning_count);
    }

    let since = cli
        .since
        .as_deref()
        .map(parse_since_timestamp)
        .transpose()?;

    let filters = AuditFilters {
        backend: cli.backend.clone(),
        session: cli.session.clone(),
        since,
        since_raw: cli.since.clone(),
    };

    let report = audit_database(&cli.db, &filters)?;
    let anomaly_count = report.anomalies.len();

    if cli.json {
        serde_json::to_writer_pretty(&mut stdout, &report)
            .map_err(|err| format!("序列化 JSON 报告失败: {err}"))?;
        writeln!(stdout).map_err(|err| format!("写入 stdout 失败: {err}"))?;
    } else {
        let rendered = render_chinese_report(&report);
        stdout
            .write_all(rendered.as_bytes())
            .map_err(|err| format!("写入 stdout 失败: {err}"))?;
    }

    Ok(anomaly_count)
}
