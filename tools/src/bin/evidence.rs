//! CLI binary for characterization evidence maintenance.

use clap::{Parser, Subcommand};
use nekos_tools::evidence::{
    check_evidence, compute_entry_line_ranges, list_entries, show_entries, upsert_source,
    CharacterizationEvidenceFile,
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

    #[arg(long, global = true, default_value = "docs/authoring/characters.md")]
    markdown_path: PathBuf,

    #[arg(long, global = true, default_value = "raw_transcripts")]
    transcripts_dir: PathBuf,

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

    /// Perform comprehensive structural, citation, and transcript alignment hygiene check
    Check,
}

fn write_stdout(s: &str) -> io::Result<bool> {
    match io::stdout().write_all(s.as_bytes()) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Ok(false),
        Err(e) => Err(e),
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();

    match cli.command {
        Commands::List { character, query } => {
            let evidence = CharacterizationEvidenceFile::load_from_path(&cli.evidence_path)?;
            let raw = fs::read_to_string(&cli.evidence_path)?;
            let line_ranges = compute_entry_line_ranges(&raw);

            let entries = list_entries(
                &evidence,
                &line_ranges,
                character.as_deref(),
                query.as_deref(),
            );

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
        }
        Commands::Show { ids, with_sources } => {
            let evidence = CharacterizationEvidenceFile::load_from_path(&cli.evidence_path)?;
            let output = show_entries(&evidence, &ids, with_sources);
            write_stdout(&output)?;
        }
        Commands::UpsertSource {
            id,
            file,
            lines,
            topic,
        } => {
            let source = upsert_source(&cli.evidence_path, &id, &file, &lines, &topic)?;
            println!(
                "Successfully upserted source '{}' ({} lines {}-{}) into {}",
                source.id,
                source.file,
                source.start_line,
                source.end_line,
                cli.evidence_path.display()
            );
        }
        Commands::Check => {
            let report = check_evidence(
                &cli.evidence_path,
                Some(&cli.markdown_path),
                cli.transcripts_dir.is_dir().then_some(&cli.transcripts_dir),
            )?;

            println!("Evidence Catalog Check Summary ({}):", cli.evidence_path.display());
            println!("  - Candidates: {}", report.candidate_count);
            println!("  - Facet Interpretations: {}", report.facet_interpretation_count);
            println!("  - Guide Interpretations: {}", report.guide_interpretation_count);
            println!("  - Sources: {}", report.source_count);
            println!("  - Markdown Citations Checked: {}", report.markdown_citation_count);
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
                eprintln!("\nHygiene check FAILED with {} errors:", report.errors.len());
                for err in &report.errors {
                    eprintln!("  - {err}");
                }
                std::process::exit(1);
            }
        }
    }

    Ok(())
}
