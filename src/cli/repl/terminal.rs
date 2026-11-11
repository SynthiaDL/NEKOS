//! Terminal interaction and result rendering, including non-interactive stdin.
use super::result::{Event, Execution, Failure};
use nekos::Result;
use nekos::components::context::TranscriptTurn;
use nekos::components::review::types::AuditResult;
use nekos::components::review::types::VerificationResult;
use nekos::components::writing::TurnDraft;
use nekos::contracts::Usage;
use nekos::contracts::persistence::GenerationAttempt;
use nekos::contracts::persistence::GenerationStage;
use std::{
    collections::HashSet,
    io::{self, IsTerminal, Write},
};

use rustyline::{DefaultEditor, error::ReadlineError};

pub(super) struct Terminal {
    interactive_editor: Option<DefaultEditor>,
}
impl Terminal {
    pub fn new() -> Result<Self> {
        Ok(Self {
            interactive_editor: io::stdin()
                .is_terminal()
                .then(DefaultEditor::new)
                .transpose()?,
        })
    }
    pub fn banner(current_session_id: Option<&str>) -> Result<()> {
        banner(&mut io::stdout().lock(), current_session_id)
    }
    pub fn render_parse_feedback(feedback: &clap::Error) -> Result<()> {
        render_parse_feedback(feedback, &mut io::stdout().lock(), &mut io::stderr().lock())
    }
    pub fn render(execution: &Execution) -> Result<()> {
        render(
            execution,
            &mut io::stdout().lock(),
            &mut io::stderr().lock(),
        )
    }
    pub fn read_line(&mut self, current_session_id: Option<&str>) -> Result<Option<String>> {
        let prompt = format!("{}> ", current_session_id.map_or("no-session", short_id));
        if let Some(interactive_editor) = &mut self.interactive_editor {
            return match interactive_editor.readline(&prompt) {
                Ok(line) => Ok(Some(line)),
                Err(ReadlineError::Interrupted) => Ok(Some(String::new())),
                Err(ReadlineError::Eof) => Ok(None),
                Err(error) => Err(error.into()),
            };
        }
        let mut out = io::stdout().lock();
        write!(out, "{prompt}")?;
        out.flush()?;
        let mut line = String::new();
        if io::stdin().read_line(&mut line)? == 0 {
            Ok(None)
        } else {
            Ok(Some(line))
        }
    }
    pub fn record_input(&mut self, input: &str) -> Result<()> {
        if let Some(interactive_editor) = &mut self.interactive_editor {
            interactive_editor.add_history_entry(input)?;
        }
        Ok(())
    }
}

fn banner(out: &mut impl Write, current_session_id: Option<&str>) -> Result<()> {
    writeln!(out, "NEKOS persistent RP runtime")?;
    match current_session_id {
        Some(id) => writeln!(out, "Loaded latest session {id}")?,
        None => writeln!(out, "No sessions yet. Use :new to create one.")?,
    }
    writeln!(
        out,
        "Use :help for commands, or :<command> --help for details."
    )?;
    Ok(())
}

pub(super) fn render_parse_feedback(
    feedback: &clap::Error,
    out: &mut impl Write,
    err: &mut impl Write,
) -> Result<()> {
    if feedback.use_stderr() {
        write!(err, "{feedback}")?;
    } else {
        write!(out, "{feedback}")?;
    }
    Ok(())
}

pub(super) fn render(
    execution: &Execution,
    out: &mut impl Write,
    err: &mut impl Write,
) -> Result<()> {
    for event in &execution.events {
        render_event(event, out, err)?;
    }
    match &execution.failure {
        Some(Failure::Command(error)) => {
            writeln!(err, "command failed: {error:#}")?;
            writeln!(err, "Please correct the input and try again.")?;
        }
        Some(Failure::Turn(error)) => writeln!(err, "turn failed (nothing committed): {error:#}")?,
        None => {}
    }
    Ok(())
}

fn render_event(event: &Event, out: &mut impl Write, err: &mut impl Write) -> Result<()> {
    match event {
        Event::SessionCreated {
            session,
            scene,
            time,
        } => match scene {
            Some(scene) => writeln!(
                out,
                "Created session {} from scene {} (in-world time {})",
                session.id, scene, time
            )?,
            None => writeln!(
                out,
                "Created session {} (in-world time {})",
                session.id, time
            )?,
        },
        Event::SceneImported { id, path } => {
            writeln!(out, "Imported scene {id} from {}", path.display())?;
        }
        Event::SceneMissing(id) => {
            writeln!(err, "command failed: scene not found: {id}")?;
            writeln!(
                err,
                "Use :scene list to inspect available files, or :scene load <path>."
            )?;
        }
        Event::SceneWarning(warning) => writeln!(
            err,
            "scene scan warning: {}: {:#}",
            warning.path.display(),
            warning.error
        )?,
        Event::PlayerRequired => writeln!(
            err,
            "cannot create session: set player_character in the runtime configuration"
        )?,
        Event::SceneLoaded(scene) => writeln!(out, "Loaded scene {} ({})", scene.id, scene.title)?,
        Event::Scenes { imported, files } => render_scenes(out, imported, files)?,
        Event::Sessions(sessions) => render_sessions(out, sessions)?,
        Event::SessionLoaded(id) => writeln!(out, "Loaded session {id}")?,
        Event::Exported { path, turns } => {
            writeln!(out, "Exported {turns} turns to {}", path.display())?;
        }
        Event::Player(player) => writeln!(
            out,
            "{}",
            if player.is_empty() {
                "(not set)"
            } else {
                player
            }
        )?,
        Event::PlayerSet(player) => writeln!(out, "Player-controlled character set to {player}.")?,
        Event::Forked { session, turn } => {
            writeln!(out, "Forked session {} before turn {turn}", session.id)?;
        }
        Event::State(context) => render_state(out, context)?,
        Event::Planning(state) => writeln!(
            out,
            "Planning state:\n{}",
            serde_json::to_string_pretty(state)?
        )?,
        Event::Drama { state, turn, view } => writeln!(
            out,
            "{}",
            super::drama_debug::format(state.as_deref(), *turn, view.as_deref())?
        )?,
        Event::Context { scene } => {
            writeln!(out, "[scene context]\n{}", empty_label(scene))?;
        }
        Event::History(entries) => render_history(out, entries)?,
        Event::Attempts { total, rows } => {
            if *total > rows.len() {
                writeln!(
                    out,
                    "(showing latest {} of {total}; use :debug attempt <id> for details)",
                    rows.len()
                )?;
            }
            for (attempt, stages) in rows {
                render_attempt_row(out, attempt, stages)?;
            }
        }
        Event::AttemptMissing(selector) => writeln!(
            err,
            "command failed: no generation attempt matches {selector:?}"
        )?,
        Event::AttemptAmbiguous(selector) => writeln!(
            err,
            "command failed: attempt prefix {selector:?} is ambiguous"
        )?,
        Event::Attempt { attempt, stages } => render_attempt(out, attempt, stages)?,
        Event::Turn(turn) => render_turn(out, turn)?,
    }
    Ok(())
}
fn render_attempt_row(
    out: &mut impl Write,
    attempt: &GenerationAttempt,
    stages: &[GenerationStage],
) -> Result<()> {
    let usage = stages.iter().map(|s| &s.usage).sum::<Usage>();
    writeln!(
        out,
        "attempt={} status={} request={} parent={} stages={} tokens=in:{} cached:{} out:{} visible:{} reasoning:{} total:{}{}",
        short_id(&attempt.id),
        attempt.status,
        short_id(&attempt.request_id),
        attempt.parent_turn_id.as_deref().map_or("-", short_id),
        stages.len(),
        usage.input_tokens,
        usage.cached_input_tokens,
        usage.output_tokens,
        usage.visible_output_tokens,
        usage.reasoning_tokens,
        usage.total_tokens,
        attempt
            .status
            .error()
            .map_or(String::new(), |e| format!(" error={e}"))
    )?;
    Ok(())
}
/// Decode historical stage logs only; active caches use the inference contract.
#[derive(serde::Deserialize)]
struct HistoricalCacheDiagnostic {
    cache_name: String,
    cached_tokens: u64,
    expires_at: String,
    anchor_turn_id: Option<String>,
}
fn short_id(id: &str) -> &str {
    id.get(..8).unwrap_or(id)
}

fn empty_label(value: &str) -> &str {
    if value.trim().is_empty() {
        "(empty)"
    } else {
        value
    }
}

fn print_stage_detail(out: &mut impl Write, stage: &GenerationStage) -> Result<()> {
    writeln!(
        out,
        "\n[{} {}:{} model={}]\ntiming: duration_ms={} requests={} retry_wait_ms={}\nusage: input={} cached={} output={} visible={} reasoning={} total={}",
        stage.stage_index,
        stage.backend,
        stage.stage,
        stage.model,
        stage.duration_ms,
        stage.request_attempts,
        stage.retry_wait_ms,
        stage.usage.input_tokens,
        stage.usage.cached_input_tokens,
        stage.usage.output_tokens,
        stage.usage.visible_output_tokens,
        stage.usage.reasoning_tokens,
        stage.usage.total_tokens
    )?;
    if stage.stage == "writer_draft" || stage.stage.starts_with("writer_revision") {
        if let Ok(draft) = serde_json::from_str::<TurnDraft>(&stage.output) {
            writeln!(
                out,
                "elapsed_minutes: {}\n{}",
                draft.elapsed_minutes, draft.narrative
            )?;
            if !draft.options.is_empty() {
                writeln!(out, "options:")?;
                for option in draft.options {
                    writeln!(out, "  - {} => {}", option.label, option.input)?;
                }
            }
            return Ok(());
        }
    } else if stage.stage.starts_with("audit_") || stage.stage.starts_with("revision_continuity_") {
        if let Ok(audit) = serde_json::from_str::<AuditResult>(&stage.output) {
            writeln!(
                out,
                "outcome: {}\nelapsed_minutes: {}\n{}",
                if audit.requires_revision {
                    "revise"
                } else {
                    "pass"
                },
                audit
                    .elapsed_minutes
                    .map_or_else(|| "null".to_owned(), |minutes| minutes.to_string()),
                audit.review
            )?;
            return Ok(());
        }
    } else if stage.stage.starts_with("verification") {
        if let Ok(verification) = serde_json::from_str::<VerificationResult>(&stage.output) {
            writeln!(
                out,
                "outcome: {}\n{}",
                if verification.passed {
                    "pass"
                } else {
                    "revise"
                },
                verification.review
            )?;
            return Ok(());
        }
    } else if (stage.stage == "cache_create" || stage.stage == "cache_renew")
        && let Ok(cache) = serde_json::from_str::<HistoricalCacheDiagnostic>(&stage.output)
    {
        writeln!(
            out,
            "cache: {} tokens={} expires={} anchor={}",
            cache.cache_name,
            cache.cached_tokens,
            cache.expires_at,
            cache.anchor_turn_id.as_deref().map_or("-", short_id)
        )?;
        return Ok(());
    }
    writeln!(out, "{}", stage.output)?;
    Ok(())
}

fn render_scenes(
    out: &mut impl Write,
    imported: &[nekos::contracts::persistence::Scene],
    files: &[(std::path::PathBuf, nekos::components::scenes::SceneFile)],
) -> Result<()> {
    let ids: HashSet<_> = imported.iter().map(|s| s.id.as_str()).collect();
    writeln!(out, "Imported scenes:")?;
    if imported.is_empty() {
        writeln!(out, "  (none)")?;
    }
    for scene in imported {
        writeln!(out, "  {}  {}", scene.id, scene.title)?;
    }
    writeln!(out, "Scene files:")?;
    if files.is_empty() {
        writeln!(out, "  (none found under scenes/)")?;
    }
    for (path, scene) in files {
        writeln!(
            out,
            "  {}  {}  [{}]  {}",
            scene.id(),
            scene.title(),
            if ids.contains(scene.id().as_str()) {
                "imported"
            } else {
                "available"
            },
            path.display()
        )?;
    }

    Ok(())
}
fn render_sessions(
    out: &mut impl Write,
    sessions: &[(nekos::contracts::persistence::Session, String)],
) -> Result<()> {
    for (session, time) in sessions {
        writeln!(
            out,
            "{}  player={}  time={}  last={}",
            session.id,
            if session.player_character.is_empty() {
                "-"
            } else {
                &session.player_character
            },
            time,
            session.last_turn_id.as_deref().map_or("-", short_id)
        )?;
    }

    Ok(())
}
fn render_state(
    out: &mut impl Write,
    context: &nekos::components::context::StoryContext,
) -> Result<()> {
    writeln!(
        out,
        "session={} player={} scene={} time={} turns={} last={}",
        context.session.id,
        context.session.player_character,
        context.session.scene_id.as_deref().unwrap_or("-"),
        context.current_time,
        context.transcript.len(),
        context
            .session
            .last_turn_id
            .as_deref()
            .map_or("-", short_id)
    )?;
    writeln!(
        out,
        "context: scene={} chars, transcript={} chars",
        context.scene_context.chars().count(),
        context
            .transcript
            .iter()
            .map(|e| e.turn.user_input.chars().count() + e.narrative.chars().count())
            .sum::<usize>()
    )?;

    Ok(())
}
fn render_attempt(
    out: &mut impl Write,
    attempt: &GenerationAttempt,
    stages: &[GenerationStage],
) -> Result<()> {
    writeln!(
        out,
        "attempt={} status={} request={} parent={}",
        attempt.id,
        attempt.status,
        attempt.request_id,
        attempt.parent_turn_id.as_deref().unwrap_or("-")
    )?;
    if let Some(error) = attempt.status.error() {
        writeln!(out, "error: {error}")?;
    }
    let usage = stages.iter().map(|s| &s.usage).sum::<Usage>();
    writeln!(
        out,
        "usage: input={} cached={} output={} visible={} reasoning={} total={}",
        usage.input_tokens,
        usage.cached_input_tokens,
        usage.output_tokens,
        usage.visible_output_tokens,
        usage.reasoning_tokens,
        usage.total_tokens
    )?;
    for stage in stages {
        print_stage_detail(out, stage)?;
    }

    Ok(())
}
fn render_history(out: &mut impl Write, entries: &[TranscriptTurn]) -> Result<()> {
    for entry in entries {
        writeln!(
            out,
            "\n[turn {} seq={} time={}]\nuser: {}\n{}",
            entry.turn.id,
            entry.turn.turn_sequence,
            entry.turn.end_time,
            entry.turn.user_input,
            entry.narrative
        )?;
    }

    Ok(())
}

fn render_turn(out: &mut impl Write, turn: &nekos::components::turns::CompletedTurn) -> Result<()> {
    writeln!(out, "\n{}", turn.narrative)?;
    for (index, option) in turn.options.iter().enumerate() {
        writeln!(out, "{}. {}", index + 1, option.label)?;
    }
    writeln!(out, "\n[turn {} · {}]", turn.turn_id, turn.end_time)?;

    Ok(())
}
