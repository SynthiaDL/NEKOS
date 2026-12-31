//! Terminal interaction and interactive REPL loop, including non-interactive stdin.
use crate::session::{
    command::Command,
    execute::Executor,
    handle_turn_ctrl_c, prewarm, render, report_worker,
    result::{Event, Execution, SessionEcho},
    selector::short_id,
};
use futures::{FutureExt, StreamExt, stream::FuturesUnordered};
use nekos::{
    Result,
    orchestrator::{Orchestrator, TurnProgress},
};
use nekos_inference::types::StructuredClient;
use rustyline::{
    Editor, Helper,
    completion::{Completer, FilenameCompleter, Pair},
    error::ReadlineError,
    highlight::Highlighter,
    hint::Hinter,
    history::DefaultHistory,
    validate::Validator,
};
use std::io::{self, IsTerminal, Write};

const COMMANDS: &[&str] = &[
    ":quit",
    ":continue",
    ":retry",
    ":adv-retry",
    ":options",
    ":choose",
    ":choose --edit",
    ":session",
    ":session list",
    ":session new",
    ":session new --file",
    ":session load",
    ":scene",
    ":scene list",
    ":export",
    ":export --force",
    ":player",
    ":fork",
    ":fork --before",
    ":debug",
    ":debug state",
    ":debug context",
    ":debug config",
    ":debug lanes",
    ":debug adv",
    ":debug adv json",
    ":debug options",
    ":debug options json",
    ":debug planning",
    ":debug planning background",
    ":debug planning relationships",
    ":debug planning json",
    ":debug drama",
    ":debug drama draw",
    ":debug drama history",
    ":debug drama json",
    ":debug drama show",
    ":debug history",
    ":debug history --all",
    ":debug history --limit",
    ":debug history --turn",
    ":debug attempts",
    ":debug attempts --all",
    ":debug attempts --limit",
    ":debug attempts --kind",
    ":debug attempts --status",
    ":debug attempt",
    ":debug attempt --turn",
    ":debug attempt --kind",
    ":debug attempt --stage",
    ":debug attempt --input",
    ":help",
];

pub(crate) struct ReplHelper {
    pub(crate) file_completer: FilenameCompleter,
    pub(crate) scene_ids: Vec<String>,
    pub(crate) session_ids: Vec<String>,
}

impl Helper for ReplHelper {}
impl Highlighter for ReplHelper {}
impl Hinter for ReplHelper {
    type Hint = String;
}
impl Validator for ReplHelper {}
impl Completer for ReplHelper {
    type Candidate = Pair;

    fn complete(
        &self,
        line: &str,
        pos: usize,
        ctx: &rustyline::Context<'_>,
    ) -> rustyline::Result<(usize, Vec<Pair>)> {
        let prefix = &line[..pos];
        if let Some(rest) = prefix.strip_prefix(":export") {
            let after_export = rest.trim_start();
            if rest.len() > after_export.len() {
                if after_export.starts_with("--force ") || after_export.starts_with("-f ") {
                    return self.file_completer.complete(line, pos, ctx);
                }
                if !after_export.starts_with('-') {
                    return self.file_completer.complete(line, pos, ctx);
                }
            }
        }
        if let Some(rest) = prefix.strip_prefix(":session") {
            let after_session = rest.trim_start();
            if rest.len() > after_session.len() {
                if let Some(sub_rest) = after_session.strip_prefix("load") {
                    let arg = sub_rest.trim_start();
                    if sub_rest.len() > arg.len() {
                        let start = pos - arg.len();
                        let matches: Vec<Pair> = self
                            .session_ids
                            .iter()
                            .filter(|id| id.starts_with(arg))
                            .map(|id| Pair {
                                display: (*id).clone(),
                                replacement: (*id).clone(),
                            })
                            .collect();
                        return Ok((start, matches));
                    }
                } else if let Some(sub_rest) = after_session.strip_prefix("new") {
                    let arg = sub_rest.trim_start();
                    if sub_rest.len() > arg.len() {
                        if arg.starts_with("--file ") || arg.starts_with("-f ") {
                            return self.file_completer.complete(line, pos, ctx);
                        }
                        if !arg.starts_with('-') {
                            let start = pos - arg.len();
                            let matches: Vec<Pair> = self
                                .scene_ids
                                .iter()
                                .filter(|id| id.starts_with(arg))
                                .map(|id| Pair {
                                    display: (*id).clone(),
                                    replacement: (*id).clone(),
                                })
                                .collect();
                            return Ok((start, matches));
                        }
                    }
                }
            }
        }
        if prefix.starts_with(':') {
            let matches: Vec<Pair> = COMMANDS
                .iter()
                .filter(|cmd| cmd.starts_with(prefix))
                .map(|cmd| Pair {
                    display: (*cmd).to_owned(),
                    replacement: (*cmd).to_owned(),
                })
                .collect();
            return Ok((0, matches));
        }
        Ok((pos, Vec::new()))
    }
}

pub(crate) struct Terminal {
    interactive_editor: Option<Editor<ReplHelper, DefaultHistory>>,
    consecutive_interrupts: u8,
    next_prefill: Option<String>,
}

impl Terminal {
    pub(crate) fn new() -> Result<Self> {
        let interactive_editor = if io::stdin().is_terminal() {
            let mut editor = Editor::<ReplHelper, DefaultHistory>::new()?;
            editor.set_helper(Some(ReplHelper {
                file_completer: FilenameCompleter::new(),
                scene_ids: Vec::new(),
                session_ids: Vec::new(),
            }));
            Some(editor)
        } else {
            None
        };
        Ok(Self {
            interactive_editor,
            consecutive_interrupts: 0,
            next_prefill: None,
        })
    }

    pub(crate) fn set_prefill(&mut self, prefill: String) {
        self.next_prefill = Some(prefill);
    }

    pub(crate) fn is_interactive(&self) -> bool {
        self.interactive_editor.is_some()
    }

    pub(crate) fn update_completions(&mut self, scene_ids: Vec<String>, session_ids: Vec<String>) {
        if let Some(editor) = &mut self.interactive_editor
            && let Some(helper) = editor.helper_mut()
        {
            helper.scene_ids = scene_ids;
            helper.session_ids = session_ids;
        }
    }

    pub(crate) fn banner(
        notice: &str,
        echo: Option<&SessionEcho>,
        warning: Option<&str>,
    ) -> Result<()> {
        if let Some(warning) = warning {
            writeln!(io::stderr().lock(), "{warning}")?;
        }
        render::banner(&mut io::stdout().lock(), notice, echo)
    }

    pub(crate) fn render_parse_feedback(feedback: &clap::Error) -> Result<()> {
        render::render_parse_feedback(feedback, &mut io::stdout().lock(), &mut io::stderr().lock())
    }

    pub(crate) fn render(execution: &Execution) -> Result<()> {
        render::render(
            execution,
            &mut io::stdout().lock(),
            &mut io::stderr().lock(),
        )
    }

    pub(crate) fn progress_reporter() -> impl Fn(TurnProgress) + Send + Sync {
        let show_progress = io::stderr().is_terminal();
        move |progress: TurnProgress| {
            if show_progress {
                let _ = writeln!(io::stderr().lock(), "{}", progress.description());
            }
        }
    }

    pub(crate) fn print_cancelling() {
        crate::session::print_cancelling();
    }

    pub(crate) fn read_line(&mut self, current_session_id: Option<&str>) -> Result<Option<String>> {
        let prompt = format!("{}> ", current_session_id.map_or("(未选择会话)", short_id));
        let mut accumulated = String::new();
        let mut is_continuation = false;

        loop {
            let line_result = if let Some(interactive_editor) = &mut self.interactive_editor {
                let current_prompt = if is_continuation { ".. " } else { &prompt };
                let read = if !is_continuation && let Some(prefill) = self.next_prefill.take() {
                    interactive_editor.readline_with_initial(current_prompt, (&prefill, ""))
                } else {
                    interactive_editor.readline(current_prompt)
                };
                match read {
                    Ok(line) => {
                        self.consecutive_interrupts = 0;
                        Some(line)
                    }
                    Err(ReadlineError::Interrupted) => {
                        if is_continuation {
                            accumulated.clear();
                            self.consecutive_interrupts = 0;
                            return Ok(Some(String::new()));
                        }
                        self.consecutive_interrupts = self.consecutive_interrupts.saturating_add(1);
                        if self.consecutive_interrupts == 1 {
                            eprintln!("（再按一次 Ctrl+C 或输入 :quit 退出）");
                            return Ok(Some(String::new()));
                        }
                        return Ok(None);
                    }
                    Err(ReadlineError::Eof) => None,
                    Err(error) => return Err(error.into()),
                }
            } else {
                let mut line = String::new();
                if io::stdin().read_line(&mut line)? == 0 {
                    None
                } else {
                    if line.ends_with('\n') {
                        line.pop();
                        if line.ends_with('\r') {
                            line.pop();
                        }
                    }
                    Some(line)
                }
            };

            let Some(line) = line_result else {
                if accumulated.is_empty() {
                    return Ok(None);
                }
                return Ok(Some(accumulated));
            };

            let trimmed = line.trim_end();
            if trimmed.ends_with('\\') && !trimmed.ends_with(r"\\") {
                let without_slash = &trimmed[..trimmed.len() - 1];
                accumulated.push_str(without_slash);
                accumulated.push('\n');
                is_continuation = true;
            } else {
                accumulated.push_str(&line);
                return Ok(Some(accumulated));
            }
        }
    }

    pub(crate) fn record_input(&mut self, input: &str) -> Result<()> {
        if let Some(interactive_editor) = &mut self.interactive_editor {
            interactive_editor.add_history_entry(input)?;
        }
        Ok(())
    }
}

pub(crate) async fn run_loop<
    W: StructuredClient + 'static,
    C: StructuredClient + 'static,
    P: StructuredClient + 'static,
>(
    runtime: &std::sync::Arc<Orchestrator<W, C, P>>,
    executor: &mut Executor<'_, W, C, P>,
    mut terminal: Terminal,
    workers: &mut FuturesUnordered<nekos::orchestrator::PrewarmWorker>,
) -> Result<std::process::ExitCode> {
    let initial_echo = executor.initial_echo().await;
    Terminal::banner(
        runtime.catalog().notice(),
        initial_echo.as_ref(),
        executor.initial_warning.take().as_deref(),
    )?;
    loop {
        while let Some(Some(result)) = workers.next().now_or_never() {
            report_worker(result);
        }
        terminal.update_completions(
            executor.available_scene_ids().await,
            executor.available_session_ids().await,
        );
        let (returned_terminal, line_result) = if terminal.is_interactive()
            && let Some(session_id) = executor.current_session_id().map(str::to_owned)
        {
            prewarm(runtime, executor, workers).await;
            tokio::task::spawn_blocking(move || {
                let res = terminal.read_line(Some(&session_id));
                (terminal, res)
            })
            .await?
        } else {
            let res = terminal.read_line(executor.current_session_id());
            (terminal, res)
        };
        terminal = returned_terminal;
        let Some(line) = line_result? else {
            break;
        };
        let input = line.trim();
        if input.is_empty() {
            continue;
        }
        terminal.record_input(input)?;
        let command = match Command::parse(input) {
            Ok(command) => command,
            Err(feedback) => {
                Terminal::render_parse_feedback(&feedback)?;
                continue;
            }
        };
        let is_turn_generating = command.generates();
        let prior_owner = executor.foreground().cloned();
        let execution = if is_turn_generating {
            let progress = Terminal::progress_reporter();
            let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel();
            let ctrl_c_task = tokio::spawn(async move {
                if handle_turn_ctrl_c(
                    tokio::signal::ctrl_c,
                    cancel_tx,
                    Terminal::print_cancelling,
                )
                .await
                {
                    std::process::exit(130);
                }
            });
            let execution = executor
                .execute_with(command, &progress, Some(cancel_rx))
                .await;
            ctrl_c_task.abort();
            execution
        } else {
            executor.execute(command).await
        };
        if executor.current_session_id() != prior_owner.as_ref().map(|owner| owner.session_id()) {
            while let Some(result) = workers.next().await {
                report_worker(result);
            }
            runtime.wait_for_cleanup().await;
        }
        Terminal::render(&execution)?;
        for event in &execution.events {
            if let Event::OptionPrefill { input, .. } = event {
                terminal.set_prefill(input.clone());
            }
        }
        if !terminal.is_interactive()
            && execution
                .events
                .iter()
                .any(|e| matches!(e, Event::TurnCancelled))
        {
            return Ok(std::process::ExitCode::from(130));
        }
        if execution.quit {
            break;
        }
    }
    Ok(std::process::ExitCode::SUCCESS)
}
