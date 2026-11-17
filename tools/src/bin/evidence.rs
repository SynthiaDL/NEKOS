//! CLI binary for characterization evidence maintenance.

use clap::{Parser, Subcommand};
use nekos_tools::evidence::{
    CatalogPaths, CharacterizationEvidenceFile, EVIDENCE_MARKDOWN_PATHS,
    check_evidence_with_catalogs, compute_entry_line_ranges, list_entries, remove_candidates,
    show_entries, upsert_candidate, upsert_facet_interpretation, upsert_source,
};
use std::fs;
use std::io::{self, Write as _};
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "evidence")]
#[command(about = "Zero-config exploration and hygiene maintenance for characterization evidence")]
struct Cli {
    #[arg(
        long,
        global = true,
        default_value = "docs/reference/characterization-evidence.json"
    )]
    evidence_path: PathBuf,

    /// Citation documents to check; repeat to replace the repository's complete list.
    #[arg(long, global = true, default_values = EVIDENCE_MARKDOWN_PATHS)]
    markdown_path: Vec<PathBuf>,

    #[arg(long, global = true, default_value = "raw_transcripts")]
    transcripts_dir: PathBuf,

    #[arg(long, global = true, default_value = "prompts/drama-facets.json")]
    facets_path: PathBuf,

    #[arg(
        long,
        global = true,
        default_value = "prompts/drama-characterizations.json"
    )]
    characterizations_path: PathBuf,

    #[arg(
        long,
        global = true,
        default_value = "prompts/relationship-groups.json"
    )]
    groups_path: PathBuf,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// List evidence catalog entries matching character or query
    List {
        #[arg(short, long)]
        character: Option<String>,

        #[arg(short, long)]
        query: Option<String>,
    },

    /// Show detailed evidence item and optional referenced source excerpts
    Show {
        #[arg(required = true)]
        ids: Vec<String>,

        #[arg(short = 's', long)]
        with_sources: bool,
    },

    /// Upsert a transcript source excerpt from raw TSV file
    UpsertSource {
        #[arg(long)]
        id: String,

        #[arg(long)]
        file: PathBuf,

        #[arg(long)]
        lines: String,

        #[arg(long, default_value = "")]
        topic: String,
    },

    /// Insert or update a candidate evidence record in `.candidates`
    UpsertCandidate {
        #[arg(long)]
        id: String,

        /// Comma-separated or repeated source IDs (omit when updating only portability/scope)
        #[arg(long = "source-ref", value_delimiter = ',')]
        source_refs: Option<Vec<String>>,

        #[arg(long)]
        portability: Option<String>,

        #[arg(long)]
        scope: Option<String>,
    },

    /// Remove one or more candidate records from `.candidates`
    RemoveCandidate {
        #[arg(required = true)]
        ids: Vec<String>,

        /// Also delete sources owned by removed candidates that have zero remaining references
        #[arg(long)]
        prune_orphan_sources: bool,
    },

    /// Insert or update a facet interpretation record in `.facet_interpretations`
    UpsertFacet {
        #[arg(long)]
        id: String,

        #[arg(long)]
        candidate: Option<String>,

        /// Comma-separated or repeated source IDs (omit when updating only reason/limits)
        #[arg(long = "source-ref", value_delimiter = ',')]
        source_refs: Option<Vec<String>>,

        #[arg(long)]
        reason: Option<String>,

        #[arg(long = "limit")]
        limits: Option<Vec<String>>,
    },

    /// Perform comprehensive structural, catalog alignment, citation, and transcript check
    Check,
}

fn write_stdout(s: &str) -> io::Result<bool> {
    match io::stdout().write_all(s.as_bytes()) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Ok(false),
        Err(e) => Err(e),
    }
}

fn run_list(
    cli: &Cli,
    character: Option<&str>,
    query: Option<&str>,
) -> Result<(), Box<dyn std::error::Error>> {
    let evidence = CharacterizationEvidenceFile::load_from_path(&cli.evidence_path)?;
    let raw = fs::read_to_string(&cli.evidence_path)?;
    let line_ranges = compute_entry_line_ranges(&raw);
    let entries = list_entries(&evidence, &line_ranges, character, query);

    if !write_stdout(&format!(
        "Matched {} evidence entries in {}:\n",
        entries.len(),
        cli.evidence_path.display()
    ))? {
        return Ok(());
    }
    for e in entries {
        let range_str = if e.start_line > 0 {
            format!("L{}-L{}", e.start_line, e.end_line)
        } else {
            "unindexed".to_string()
        };
        if !write_stdout(&format!(
            "[{:<21}] {:<38} ({:<11}): {}\n",
            e.section, e.id, range_str, e.summary
        ))? {
            return Ok(());
        }
    }
    Ok(())
}

fn run_check(cli: &Cli) -> Result<(), Box<dyn std::error::Error>> {
    let report = check_evidence_with_catalogs(
        &cli.evidence_path,
        &cli.markdown_path
            .iter()
            .map(PathBuf::as_path)
            .collect::<Vec<_>>(),
        cli.transcripts_dir.is_dir().then_some(&cli.transcripts_dir),
        CatalogPaths {
            facets_path: Some(&cli.facets_path),
            characterizations_path: Some(&cli.characterizations_path),
            groups_path: Some(&cli.groups_path),
        },
    )?;

    println!(
        "Evidence Catalog Check Summary ({}):",
        cli.evidence_path.display()
    );
    println!("  - Markdown Files Checked: {}", report.markdown_file_count);
    println!("  - Candidates: {}", report.candidate_count);
    println!(
        "  - Facet Interpretations: {}",
        report.facet_interpretation_count
    );
    println!(
        "  - Guide Interpretations: {}",
        report.guide_interpretation_count
    );
    println!("  - Sources: {}", report.source_count);
    println!(
        "  - Markdown Citations Checked: {}",
        report.markdown_citation_count
    );
    if report.catalog_checked {
        println!(
            "  - Production Catalog Alignment: Verified ({}, {}, {})",
            cli.facets_path.display(),
            cli.characterizations_path.display(),
            cli.groups_path.display()
        );
    }
    if report.tsv_skipped {
        println!("  - Raw TSV Transcripts: Skipped (no local raw_transcripts directory)");
    } else {
        println!(
            "  - Raw TSV Transcripts: {} sources verified against local TSVs",
            report.tsv_verified_sources
        );
    }

    if report.errors.is_empty() {
        println!("\nHygiene check PASSED with 0 errors.");
    } else {
        eprintln!(
            "\nHygiene check FAILED with {} errors:",
            report.errors.len()
        );
        for err in &report.errors {
            eprintln!("  - {err}");
        }
        std::process::exit(1);
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();

    match &cli.command {
        Commands::List { character, query } => {
            run_list(&cli, character.as_deref(), query.as_deref())?;
        }
        Commands::Show { ids, with_sources } => {
            let evidence = CharacterizationEvidenceFile::load_from_path(&cli.evidence_path)?;
            let output = show_entries(&evidence, ids, *with_sources);
            write_stdout(&output)?;
        }
        Commands::UpsertSource {
            id,
            file,
            lines,
            topic,
        } => {
            let source = upsert_source(&cli.evidence_path, id, file, lines, topic)?;
            println!(
                "Successfully upserted source '{}' ({} lines {}-{}) into {}",
                source.id,
                source.file,
                source.start_line,
                source.end_line,
                cli.evidence_path.display()
            );
        }
        Commands::UpsertCandidate {
            id,
            source_refs,
            portability,
            scope,
        } => {
            let entry = upsert_candidate(
                &cli.evidence_path,
                id,
                source_refs.clone(),
                portability.clone(),
                scope.clone(),
            )?;
            println!(
                "Successfully upserted candidate '{}' ({} source_refs) into {}",
                entry.id,
                entry.source_refs.len(),
                cli.evidence_path.display()
            );
        }
        Commands::RemoveCandidate {
            ids,
            prune_orphan_sources,
        } => {
            let res = remove_candidates(&cli.evidence_path, ids, *prune_orphan_sources)?;
            println!(
                "Removed {} candidate(s) from {}: {}",
                res.removed_candidates.len(),
                cli.evidence_path.display(),
                res.removed_candidates.join(", ")
            );
            if !res.pruned_sources.is_empty() {
                println!(
                    "Pruned {} orphaned source(s): {}",
                    res.pruned_sources.len(),
                    res.pruned_sources.join(", ")
                );
            }
        }
        Commands::UpsertFacet {
            id,
            candidate,
            source_refs,
            reason,
            limits,
        } => {
            let entry = upsert_facet_interpretation(
                &cli.evidence_path,
                id,
                candidate.clone(),
                source_refs.clone(),
                reason.clone(),
                limits.clone(),
            )?;
            println!(
                "Successfully upserted facet interpretation '{}' ({} source_refs) into {}",
                entry.entry_id(),
                entry.source_refs.len(),
                cli.evidence_path.display()
            );
        }
        Commands::Check => run_check(&cli)?,
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_uses_complete_default_list_and_explicit_paths_replace_it() {
        let cli = Cli::try_parse_from(["evidence", "check"]).unwrap();
        assert_eq!(
            cli.markdown_path,
            EVIDENCE_MARKDOWN_PATHS
                .iter()
                .map(PathBuf::from)
                .collect::<Vec<_>>()
        );
        let cli = Cli::try_parse_from([
            "evidence",
            "--markdown-path",
            "a.md",
            "--markdown-path",
            "b.md",
            "check",
        ])
        .unwrap();
        assert_eq!(
            cli.markdown_path,
            vec![PathBuf::from("a.md"), PathBuf::from("b.md")]
        );
    }
}
