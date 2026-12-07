//! Terminal interaction and result rendering, including non-interactive stdin.
use super::{
    command::PlanningAction,
    result::{Event, Execution, Failure, SessionEcho, SessionRow},
    selector::short_id,
};
use nekos::Result;
use nekos::components::context::TranscriptTurn;
use nekos::components::options::{CheckedStoredOptions, OptionSet, SuggestedOption};
use nekos::components::review::types::AuditResult;
use nekos::components::review::types::VerificationResult;
use nekos::components::writing::TurnDraft;
use nekos::orchestrator::{ContextWarningNotice, DebugConfigInfo, find_context_limit_error};
use nekos_contracts::Usage;
use nekos_contracts::backend::BackendConversation;
use nekos_contracts::persistence::CheckedGenerationAttempt;
use nekos_contracts::persistence::GenerationStage;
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
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

const COMMANDS: &[&str] = &[
    ":quit",
    ":continue",
    ":retry",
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

pub(super) struct ReplHelper {
    pub(super) file_completer: FilenameCompleter,
    pub(super) scene_ids: Vec<String>,
    pub(super) session_ids: Vec<String>,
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

pub(super) struct Terminal {
    interactive_editor: Option<Editor<ReplHelper, DefaultHistory>>,
    consecutive_interrupts: u8,
    next_prefill: Option<String>,
}

impl Terminal {
    pub fn new() -> Result<Self> {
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

    pub fn set_prefill(&mut self, prefill: String) {
        self.next_prefill = Some(prefill);
    }

    pub fn is_interactive(&self) -> bool {
        self.interactive_editor.is_some()
    }

    pub fn update_completions(&mut self, scene_ids: Vec<String>, session_ids: Vec<String>) {
        if let Some(editor) = &mut self.interactive_editor
            && let Some(helper) = editor.helper_mut()
        {
            helper.scene_ids = scene_ids;
            helper.session_ids = session_ids;
        }
    }

    pub fn banner(echo: Option<&SessionEcho>, warning: Option<&str>) -> Result<()> {
        if let Some(warning) = warning {
            writeln!(io::stderr().lock(), "{warning}")?;
        }
        banner(&mut io::stdout().lock(), echo)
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

    pub fn record_input(&mut self, input: &str) -> Result<()> {
        if let Some(interactive_editor) = &mut self.interactive_editor {
            interactive_editor.add_history_entry(input)?;
        }
        Ok(())
    }
}

pub(super) fn banner(out: &mut impl Write, echo: Option<&SessionEcho>) -> Result<()> {
    if !io::stdin().is_terminal() {
        return Ok(());
    }
    render_banner(out, echo)
}

pub(super) fn render_banner(out: &mut impl Write, echo: Option<&SessionEcho>) -> Result<()> {
    writeln!(out, "NEKOS 持久化 RP 运行时")?;
    if let Some(echo) = echo {
        render_session_echo(out, echo)?;
    } else {
        writeln!(
            out,
            "当前未选择会话。使用 :scene list 查看可用场景，使用 :session new 创建会话，或使用 :session load 加载已有会话。"
        )?;
        writeln!(
            out,
            "输入 :help 查看可用命令，或 :<命令> --help 查看命令详情。"
        )?;
    }
    Ok(())
}

fn render_session_echo(out: &mut impl Write, echo: &SessionEcho) -> Result<()> {
    let fork_str = echo.fork_origin.as_ref().map_or("-".to_owned(), |orig| {
        format!(
            "{}:{}",
            short_id(&orig.session_id),
            orig.head.as_deref().map_or("-", short_id)
        )
    });
    writeln!(
        out,
        "[会话 {} · 场景 {} · 角色 {} · 共 {} 轮 · 时间 {} · 分叉来源 {}]",
        short_id(&echo.session_id),
        echo.scene_id.as_deref().unwrap_or("-"),
        if echo.player_character.is_empty() {
            "-"
        } else {
            &echo.player_character
        },
        echo.turn_count,
        echo.world_time,
        fork_str
    )?;
    if let Some(latest) = &echo.latest_turn {
        writeln!(
            out,
            "\n[第 {} 轮 · 时间 {}]",
            latest.turn_sequence, latest.end_time
        )?;
        if !latest.user_input.is_empty() {
            writeln!(out, "玩家输入: {}", latest.user_input)?;
        }
        writeln!(out, "\n{}", latest.narrative)?;
    } else {
        if let Some(title) = &echo.scene_title {
            writeln!(out, "场景标题: {title}（新会话，尚未产生回合）")?;
        }
        if let Some(scene_context) = echo
            .scene_context
            .as_deref()
            .map(str::trim)
            .filter(|context| !context.is_empty())
        {
            writeln!(out, "\n[场景前情]\n{scene_context}")?;
        }
    }
    if let Some(stored) = &echo.options {
        writeln!(out)?;
        render_options_list(out, &stored.options)?;
    }
    Ok(())
}

fn render_options_list(out: &mut impl Write, options: &[SuggestedOption]) -> Result<()> {
    writeln!(out, "建议选项:")?;
    for (idx, opt) in options.iter().enumerate() {
        writeln!(out, "  {}. {}", idx + 1, opt.input)?;
        if let Some(note) = &opt.note {
            writeln!(out, "     注：{note}")?;
        }
    }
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
        Some(Failure::Command(error))
            if matches!(
                error.downcast_ref::<nekos_storage::Error>(),
                Some(nekos_storage::Error::SessionBusy(_))
            ) =>
        {
            writeln!(err, "{error}")?;
        }
        Some(Failure::Command(error)) => {
            writeln!(err, "命令执行失败: {error:#}")?;
            writeln!(err, "请修正输入后重试。")?;
        }
        Some(Failure::Turn(error)) => {
            writeln!(err, "回合执行失败（未提交任何变更）: {error:#}")?;
            if find_context_limit_error(error).is_some() {
                writeln!(
                    err,
                    "提示：模型上下文已达配置上限或被后端拒绝。可通过 :debug lanes / :debug attempt 查看占用，并考虑切换更大上下文窗口的模型、收窄审校/选项历史窗口或分叉新会话。"
                )?;
            }
        }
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
            echo,
        } => {
            match scene {
                Some(scene) => writeln!(
                    out,
                    "已创建会话 {}（场景：{}，世界时间：{}）",
                    short_id(&session.id),
                    scene,
                    time
                )?,
                None => writeln!(
                    out,
                    "已创建会话 {}（世界时间：{}）",
                    short_id(&session.id),
                    time
                )?,
            }
            if let Some(echo) = echo {
                render_session_echo(out, echo)?;
            }
        }
        Event::SceneMissing(id) => {
            writeln!(err, "命令失败：未找到场景 {id}")?;
            writeln!(
                err,
                "使用 :scene list 查看可用场景，或使用 :session new --file <path> 从指定文件创建。"
            )?;
        }
        Event::SceneWarning(warning) => writeln!(
            err,
            "场景扫描警告: {}: {:#}",
            warning.path.display(),
            warning.error
        )?,
        Event::PlayerRequired => {
            writeln!(err, "无法创建会话：请在运行时配置中指定 player_character")?;
        }
        Event::Scenes(files) => render_scenes(out, files)?,
        Event::Sessions(sessions) => render_sessions(out, sessions)?,
        Event::SessionLoaded { id, echo } => {
            writeln!(out, "已加载会话 {}", short_id(id))?;
            if let Some(echo) = echo {
                render_session_echo(out, echo)?;
            }
        }
        Event::Exported { path, turns } => {
            writeln!(out, "已导出 {turns} 轮对话至 {}", path.display())?;
        }
        Event::Player(player) => writeln!(
            out,
            "{}",
            if player.is_empty() {
                "(未设置)"
            } else {
                player
            }
        )?,
        Event::PlayerSet(player) => {
            writeln!(out, "主控角色已设置为：{player}")?;
        }
        Event::Forked {
            session,
            target_description,
            echo,
        } => {
            writeln!(
                out,
                "已分叉新会话 {}（目标：{}）",
                short_id(&session.id),
                target_description
            )?;
            if let Some(echo) = echo {
                render_session_echo(out, echo)?;
            }
        }
        Event::State(context) => render_state(out, context)?,
        Event::Config(config) => render_config(out, config)?,
        Event::Lanes {
            boundary,
            lanes,
            context_windows,
        } => render_lanes(out, boundary, lanes, context_windows)?,
        Event::DebugOptions { options, json } => {
            render_debug_options(out, options.as_ref(), *json)?;
        }
        Event::Planning { state, action } => {
            render_planning(out, state, action.as_ref())?;
        }
        Event::Drama { state, turn, view } => writeln!(
            out,
            "{}",
            super::drama_debug::format(state.as_deref(), *turn, view.as_ref())?
        )?,
        Event::Context { scene } => {
            writeln!(out, "[场景前情全文]\n{}", empty_label(scene))?;
        }
        Event::History { entries, attempts } => render_history(out, entries, attempts)?,
        Event::Attempts { total, rows } => {
            if *total > rows.len() {
                writeln!(
                    out,
                    "（显示最近 {} 条，共 {total} 条；使用 :debug attempt <id> 查看阶段详情）",
                    rows.len()
                )?;
            }
            for (attempt, stages) in rows {
                render_attempt_row(out, attempt, stages)?;
            }
        }
        Event::Attempt {
            attempt,
            stages,
            show_input,
        } => render_attempt(out, attempt, stages, *show_input)?,
        Event::Options(stored) => render_options_list(out, &stored.options)?,
        Event::OptionChosen { index, input } => {
            writeln!(out, "[选择选项 {index}] => {input}\n")?;
        }
        Event::OptionPrefill { index, .. } => {
            writeln!(out, "已预填选项 {index} 至输入行，编辑后回车发送。")?;
        }
        Event::TurnCancelled => {
            writeln!(err, "本轮已取消（未提交任何变更）")?;
        }
        Event::Turn(turn) => render_turn(out, turn)?,
        Event::ContextWarnings(warnings) => render_context_warnings(err, warnings)?,
    }
    Ok(())
}

fn render_debug_options(
    out: &mut impl Write,
    options: Option<&CheckedStoredOptions>,
    json: bool,
) -> Result<()> {
    if json {
        writeln!(out, "{}", serde_json::to_string_pretty(&options)?)?;
        return Ok(());
    }
    let Some(stored) = options else {
        writeln!(out, "当前边界暂无已生成的建议选项")?;
        return Ok(());
    };
    writeln!(out, "=== 当前边界建议选项 ===")?;
    writeln!(
        out,
        "角色: {} · 尝试: {} · 玩家提示: {}",
        stored.player_character,
        short_id(&stored.attempt_id),
        stored.player_hint.as_deref().unwrap_or("（无）")
    )?;
    for (idx, opt) in stored.options.iter().enumerate() {
        writeln!(out, "  {}. {}", idx + 1, opt.input)?;
        if let Some(note) = &opt.note {
            writeln!(out, "     注：{note}")?;
        }
    }
    Ok(())
}

fn render_attempt_row(
    out: &mut impl Write,
    attempt: &CheckedGenerationAttempt,
    stages: &[GenerationStage],
) -> Result<()> {
    let usage = stages.iter().map(|s| &s.usage).sum::<Usage>();
    let started = if attempt.created_at > 0 {
        OffsetDateTime::from_unix_timestamp(attempt.created_at)
            .ok()
            .and_then(|t| t.format(&Rfc3339).ok())
            .unwrap_or_else(|| attempt.created_at.to_string())
    } else {
        "-".to_string()
    };
    let elapsed_str = attempt.finished_at.map_or_else(
        || "-".to_string(),
        |f| format!("{}s", f.saturating_sub(attempt.created_at)),
    );
    writeln!(
        out,
        "attempt={} kind={} status={} request={} parent={} turn={} started={} elapsed={} stages={} tokens=in:{} cached:{} cache_write:{} out:{} visible:{} reasoning:{} total:{}{}",
        short_id(&attempt.id),
        attempt.kind,
        attempt.status,
        short_id(&attempt.request_id),
        attempt.parent_turn_id.as_deref().map_or("-", short_id),
        attempt.linked_turn_id.as_deref().map_or("-", short_id),
        started,
        elapsed_str,
        stages.len(),
        usage.input_tokens,
        usage.cached_input_tokens,
        usage.cache_write_input_tokens,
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

fn empty_label(value: &str) -> &str {
    if value.trim().is_empty() {
        "(空)"
    } else {
        value
    }
}

fn print_stage_detail(
    out: &mut impl Write,
    stage: &GenerationStage,
    show_input: bool,
) -> Result<()> {
    writeln!(
        out,
        "\n[{} {}:{} model={}]\ntiming: duration_ms={} requests={} retry_wait_ms={}\nusage: input={} cached={} cache_write={} output={} visible={} reasoning={} total={}",
        stage.stage_index,
        stage.backend,
        stage.stage,
        stage.model,
        stage.duration_ms,
        stage.request_attempts,
        stage.retry_wait_ms,
        stage.usage.input_tokens,
        stage.usage.cached_input_tokens,
        stage.usage.cache_write_input_tokens,
        stage.usage.output_tokens,
        stage.usage.visible_output_tokens,
        stage.usage.reasoning_tokens,
        stage.usage.total_tokens
    )?;
    let mut metadata = Vec::new();
    if let Some(cli_version) = &stage.cli_version {
        metadata.push(format!("CLI 版本={cli_version}"));
    }
    if let Some(instructions_bytes) = stage.instructions_bytes {
        metadata.push(format!("指令字节数={instructions_bytes}"));
    }
    if let Some(session_reused) = stage.session_reused {
        metadata.push(format!(
            "复用会话={}",
            if session_reused { "是" } else { "否" }
        ));
    }
    if let Some(strategy) = stage.cache_strategy {
        metadata.push(format!("缓存策略={}", strategy.as_str()));
    }
    if let Some(key) = &stage.prefix_cache_key {
        metadata.push(format!("前缀缓存键={key}"));
    }
    if let Some(compacted) = stage.compacted {
        metadata.push(format!("触发压缩={}", if compacted { "是" } else { "否" }));
    }
    match (stage.physical_input_tokens, stage.context_window) {
        (Some(tokens), Some(window)) if window > 0 => {
            let pct = nekos_inference::utilization_percent(tokens, window);
            metadata.push(format!("上下文占用={tokens}/{window} ({pct:.1}%)"));
        }
        (Some(tokens), _) => {
            metadata.push(format!("单步输入={tokens}"));
        }
        (None, Some(window)) => {
            metadata.push(format!("上下文上限={window}"));
        }
        (None, None) => {}
    }
    if !metadata.is_empty() {
        writeln!(out, "元数据: {}", metadata.join(" · "))?;
    }
    if show_input && let Some(input_text) = &stage.input {
        writeln!(out, "\n[阶段动态输入]\n{input_text}")?;
    }
    if stage.stage == "writer_draft" || stage.stage.starts_with("writer_revision") {
        if let Ok(draft) = serde_json::from_str::<TurnDraft>(&stage.output) {
            writeln!(
                out,
                "elapsed_minutes: {}\n{}",
                draft.elapsed_minutes, draft.narrative
            )?;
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
    } else if stage.stage.starts_with("verification")
        && let Ok(verification) = serde_json::from_str::<VerificationResult>(&stage.output)
    {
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
    } else if (stage.stage == "options_generation" || stage.stage.starts_with("options_repair_"))
        && let Ok(option_set) = serde_json::from_str::<OptionSet>(&stage.output)
    {
        writeln!(out, "options:")?;
        for (idx, opt) in option_set.options.iter().enumerate() {
            writeln!(out, "  {}. {}", idx + 1, opt.input)?;
            if let Some(note) = &opt.note {
                writeln!(out, "     注：{note}")?;
            }
        }
        return Ok(());
    }
    if stage.stage == "drama_draw" {
        writeln!(out, "[本地戏剧抽签诊断]")?;
        if let Ok(trace) = serde_json::from_str::<serde_json::Value>(&stage.output) {
            write!(out, "{}", super::drama_debug::counterpart_summary(&trace))?;
        }
    } else if stage.stage == "relationship_draw" {
        writeln!(out, "[本地关系机会抽签诊断]")?;
    } else if stage.stage == "proposal_rejections" {
        writeln!(out, "[提案否决与反馈记录]")?;
    } else if stage.stage == "drama_turn_tone" {
        writeln!(out, "[回合基调分类]")?;
    } else if stage.stage == "drama_reactive_comedy" {
        writeln!(out, "[反应式吐槽生成]")?;
    } else if stage.stage == "drama_comedy_escalation" {
        writeln!(out, "[连续回加码规划]")?;
    } else if stage.stage == "drama_environment_gate" {
        writeln!(out, "[外生环境门控]")?;
    } else if stage.stage == "drama_environment_design" {
        writeln!(out, "[外生环境候选构思]")?;
    } else if stage.stage == "drama_wish_gate" {
        writeln!(out, "[人物愿望门控]")?;
    } else if stage.stage == "drama_wish_generation" {
        writeln!(out, "[人物愿望构思]")?;
    } else if stage.stage == "drama_wish_seed" {
        writeln!(out, "[人物愿望三元组抽签]")?;
    } else if stage.stage.starts_with("expression_task:") && stage.stage.ends_with(":decision") {
        writeln!(out, "[表达任务决策诊断]")?;
    } else if stage.stage == "context_warning" {
        writeln!(out, "[模型上下文告警]")?;
        if let Ok(w) = serde_json::from_str::<ContextWarningNotice>(&stage.output) {
            writeln!(
                out,
                "{}（{}:{}）单步输入 {} / {} tokens（{:.1}%），告警线 {}，错误线 {}",
                w.stage,
                w.backend,
                w.model,
                w.physical_input_tokens,
                w.context_window,
                w.utilization_percent(),
                w.warn_tokens,
                w.error_tokens
            )?;
            return Ok(());
        }
    } else if stage.stage == "context_limit_exceeded" {
        writeln!(out, "[模型上下文超限拦截]")?;
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&stage.output)
            && let Some(detail) = v["detail"].as_str()
        {
            writeln!(
                out,
                "{}（{}:{}）：{}",
                v["stage"]
                    .as_str()
                    .or(v["lane"].as_str())
                    .unwrap_or("模型调用"),
                v["backend"].as_str().unwrap_or("未知后端"),
                v["model"].as_str().unwrap_or("未知模型"),
                detail
            )?;
            return Ok(());
        }
    }
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(&stage.output) {
        writeln!(out, "{}", serde_json::to_string_pretty(&value)?)?;
    } else {
        writeln!(out, "{}", stage.output)?;
    }
    Ok(())
}

fn render_scenes(
    out: &mut impl Write,
    files: &[(std::path::PathBuf, nekos::components::scenes::SceneFile)],
) -> Result<()> {
    writeln!(out, "场景文件:")?;
    if files.is_empty() {
        writeln!(out, "  (scenes/ 目录下未发现场景文件)")?;
    }
    for (path, scene) in files {
        writeln!(
            out,
            "  {}  {}  {}",
            scene.id(),
            scene.title(),
            path.display()
        )?;
    }
    Ok(())
}

fn render_sessions(out: &mut impl Write, sessions: &[SessionRow]) -> Result<()> {
    writeln!(out, "=== 会话列表 ===")?;
    if sessions.is_empty() {
        writeln!(out, "  (暂无会话)")?;
    }
    for row in sessions {
        let fork_str = row
            .session
            .fork_origin
            .as_ref()
            .map_or("-".to_owned(), |orig| {
                format!(
                    "{}:{}",
                    short_id(&orig.session_id),
                    orig.head.as_deref().map_or("-", short_id)
                )
            });
        writeln!(
            out,
            "{}  scene={}  player={}  turns={}  time={}  fork={}",
            short_id(&row.session.id),
            row.session.scene_id.as_deref().unwrap_or("-"),
            if row.session.player_character.is_empty() {
                "-"
            } else {
                &row.session.player_character
            },
            row.turn_count,
            row.time,
            fork_str
        )?;
    }
    Ok(())
}

pub(super) fn render_state(
    out: &mut impl Write,
    context: &nekos::components::context::StoryContext,
) -> Result<()> {
    writeln!(
        out,
        "session={} player={} scene={} time={} turns={} last={} revision={}",
        short_id(&context.session.id),
        context.session.player_character,
        context.session.scene_id.as_deref().unwrap_or("-"),
        context.current_time,
        context.transcript.len(),
        context
            .session
            .last_turn_id
            .as_deref()
            .map_or("-", short_id),
        context.session.context_revision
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

pub(super) fn render_config(out: &mut impl Write, config: &DebugConfigInfo) -> Result<()> {
    writeln!(out, "=== 生效配置 ===")?;
    for environment in &config.backend_environments {
        writeln!(out, "后端环境: {environment}")?;
    }
    if !config.backend_cache_strategies.is_empty() {
        writeln!(out, "后端缓存策略:")?;
        for entry in &config.backend_cache_strategies {
            writeln!(
                out,
                "  - {}: {}",
                entry.backend,
                entry.cache_strategy.as_str()
            )?;
        }
    }
    if !config.context_limits.is_empty() {
        writeln!(out, "模型上下文策略:")?;
        for limit in &config.context_limits {
            writeln!(
                out,
                "  - {}:{}: 上限 {} tokens（告警 {:.1}% / {}，错误 {:.1}% / {}）",
                limit.backend,
                limit.model,
                limit.context_window,
                limit.warn_ratio * 100.0,
                limit.warn_tokens,
                limit.error_ratio * 100.0,
                limit.error_tokens,
            )?;
        }
    }
    writeln!(out, "数据库路径: {}", config.database_path.display())?;
    writeln!(out, "返修轮数上限: {}", config.max_revision_rounds)?;
    writeln!(
        out,
        "正文初稿模型: {}:{} (history={})",
        config.writer_binding.backend,
        config.writer_binding.model,
        config.writer_history.summary()
    )?;
    writeln!(
        out,
        "正文返修模型: {}:{} (history={})",
        config.revision_writer_binding.backend,
        config.revision_writer_binding.model,
        config.revision_writer_history.summary()
    )?;
    writeln!(
        out,
        "终验模型: {}:{} (history={}, prefix_scope={})",
        config.verification_binding.backend,
        config.verification_binding.model,
        config.verification_history.summary(),
        config.verification_prefix_scope
    )?;
    writeln!(
        out,
        "连续性检查模型: {}:{} (history={}, prefix_scope={})",
        config.revision_continuity_binding.backend,
        config.revision_continuity_binding.model,
        config.revision_continuity_history.summary(),
        config.revision_continuity_prefix_scope
    )?;
    if let Some(binding) = &config.repetition_binding {
        writeln!(
            out,
            "重复检查: 启用={}, history={}, recent_window={}, focus_window={}, replay_window={}, 绑定={}:{}",
            config.repetition.enabled,
            config.repetition.history.summary(),
            config.repetition.recent_window,
            config.repetition.focus_window,
            config.repetition.replay_window,
            binding.backend,
            binding.model
        )?;
    } else {
        writeln!(
            out,
            "重复检查: 启用={}, history={}, recent_window={}, focus_window={}, replay_window={}",
            config.repetition.enabled,
            config.repetition.history.summary(),
            config.repetition.recent_window,
            config.repetition.focus_window,
            config.repetition.replay_window
        )?;
    }
    writeln!(out, "审校任务绑定:")?;
    for audit in &config.audit_bindings {
        writeln!(
            out,
            "  - {} (world={}, history={}, prefix_scope={}): {}:{}",
            audit.id,
            audit.world.as_str(),
            audit.history.summary(),
            audit.prefix_scope,
            audit.binding.backend,
            audit.binding.model
        )?;
    }
    writeln!(out, "表现任务绑定:")?;
    for task in &config.expression_tasks {
        writeln!(
            out,
            "  - {} (启用={}, history={}, recent_turns={}): {}:{}",
            task.id,
            task.enabled,
            task.history.summary(),
            task.recent_turns,
            task.binding.backend,
            task.binding.model
        )?;
    }
    writeln!(
        out,
        "规划器: 启用={}, Drama启用={}",
        config.planner_enabled, config.drama_enabled
    )?;
    if let Some(policy) = &config.counterpart_selection {
        use nekos::components::planning::drama::CounterpartSelectionConfig;
        match policy {
            CounterpartSelectionConfig::Uniform {} => writeln!(out, "对象采样: uniform（等权）")?,
            CounterpartSelectionConfig::CorePartnerBias {
                partner_pairs,
                include_player,
                core_share,
            } => {
                writeln!(
                    out,
                    "对象采样: core_partner_bias，每个核心对象占命名权重={core_share}，包含当前玩家={include_player}"
                )?;
                writeln!(
                    out,
                    "采样搭档: {}",
                    partner_pairs
                        .iter()
                        .map(|[a, b]| format!("{a}↔{b}"))
                        .collect::<Vec<_>>()
                        .join("、")
                )?;
            }
        }
    }
    if config.planner_enabled {
        if let Some(bg) = &config.background_context {
            writeln!(
                out,
                "背景更新上下文: history={}, prefix_scope={}",
                bg.history.summary(),
                bg.prefix_scope
            )?;
        }
        if let Some(windows) = &config.planning_windows {
            writeln!(
                out,
                "规划逻辑窗口: persona.metric_window={}, relationships.opportunity_window={}, characterizations.metric_window={}",
                windows.persona_metric_window,
                windows.relationships_opportunity_window,
                windows.characterizations_metric_window
            )?;
        }
        writeln!(out, "规划任务绑定:")?;
        for task in &config.planning_tasks {
            let history = task.history.map_or_else(
                || "-".into(),
                nekos::components::context::HistoryPolicy::summary,
            );
            writeln!(
                out,
                "  - {} (启用={}, history={}): {}:{}",
                task.id, task.enabled, history, task.binding.backend, task.binding.model
            )?;
        }
    }
    if let Some(fc) = &config.facet_comedy {
        writeln!(
            out,
            "侧面喜剧: 启用={}, 概率={}, 具备喜剧资格侧面={}/{}, 候选数={}, 前置审校={}",
            fc.enabled,
            fc.probability,
            fc.eligible_facets,
            fc.total_facets,
            fc.candidate_count,
            fc.comedy_review_enabled
        )?;
    }
    if let Some(history) = config.turn_tone_history {
        writeln!(out, "回合基调: 历史={}", history.summary())?;
    }
    if let Some(rc) = &config.reactive_comedy {
        writeln!(
            out,
            "反应式吐槽: 启用={}, 概率={}, 候选数={}",
            rc.enabled, rc.probability, rc.candidate_count
        )?;
    }
    if let Some(ce) = &config.comedy_escalation {
        writeln!(
            out,
            "连续回加码: 启用={}, 软上限={}, 硬上限={}",
            ce.enabled, ce.soft_beats, ce.hard_max_beats
        )?;
    }
    if let Some(setups) = &config.setups {
        writeln!(
            out,
            "伏笔设定: 候选数={}, 活跃上限={}, 定时休眠上限={}, history={}",
            setups.candidate_count,
            setups.max_active_hooks,
            setups.max_scheduled_hooks,
            setups.history.summary()
        )?;
    }
    if let Some(po) = &config.payoff {
        writeln!(
            out,
            "伏笔回收: 候选数={}, 退避阶梯={:?}, 玩家拒退避={:?}, 高压普通优先阈值={}",
            po.candidate_count,
            po.backoff_schedule_turns,
            po.player_reject_backoff_turns,
            po.ordinary_priority_pressure
        )?;
    }
    if let Some(env) = &config.environment {
        writeln!(
            out,
            "环境多样性: 启用={}, 入场概率={}, 罕见概率={}, 轮次压力={}, 分钟上限={}, 分钟步长={}, 概率除数={}, 冷却轮数={}, 去重窗口={}, 候选数={}, 门控历史={}",
            env.enabled,
            env.entry_probability,
            env.offbeat_probability,
            env.turn_pressure,
            env.minute_cap,
            env.minutes_per_pressure,
            env.probability_divisor,
            env.cooldown_turns,
            env.dedup_window,
            env.candidate_count,
            config.environment_gate_history.map_or_else(
                || "-".into(),
                nekos::components::context::HistoryPolicy::summary
            )
        )?;
    }
    if let Some(wish) = &config.wish {
        writeln!(
            out,
            "人物愿望: 启用={}, 目标池={}, 休眠上限={}, 最大留存={}, 未采纳上限={}, 生成冷却={}, 浮现冷却={}, 去重窗口={}, 轮次压力={}, 分钟上限={}, 分钟步长={}, 概率除数={}, 具备愿望资格侧面={}/{}, 门控历史={}",
            wish.enabled,
            wish.target_pool_size,
            wish.max_dormant_wishes,
            wish.max_dormant_turns,
            wish.max_unperformed_attempts,
            wish.generation_cooldown_turns,
            wish.surface_cooldown_turns,
            wish.dedup_window,
            wish.turn_pressure,
            wish.minute_cap,
            wish.minutes_per_pressure,
            wish.probability_divisor,
            wish.eligible_facets,
            wish.total_facets,
            config.wish_gate_history.map_or_else(
                || "-".into(),
                nekos::components::context::HistoryPolicy::summary
            )
        )?;
        match &wish.partner_selection {
            nekos::components::planning::drama::WishPartnerSelectionConfig::Uniform {
                include_player,
                allow_solo,
            } => writeln!(
                out,
                "愿望搭档采样: uniform（等权），包含当前玩家={include_player}，允许独自={allow_solo}"
            )?,
            nekos::components::planning::drama::WishPartnerSelectionConfig::CorePartnerBias {
                partner_pairs,
                include_player,
                core_share,
                allow_solo,
            } => {
                writeln!(
                    out,
                    "愿望搭档采样: core_partner_bias，每个核心对象占命名权重={core_share}，包含当前玩家={include_player}，允许独自={allow_solo}"
                )?;
                writeln!(
                    out,
                    "愿望搭档配对: {}",
                    partner_pairs
                        .iter()
                        .map(|[a, b]| format!("{a}↔{b}"))
                        .collect::<Vec<_>>()
                        .join("、")
                )?;
            }
        }
    }
    let history = config.options.history.summary();
    if let Some(binding) = &config.options.binding {
        writeln!(
            out,
            "建议选项: 启用={}, 数量={}, history={}, thinking={}, 纠错预算={}, 绑定={}:{}",
            config.options.enabled,
            config.options.option_count,
            history,
            config.options.thinking_enabled,
            config.options.protocol_repair_attempts,
            binding.backend,
            binding.model
        )?;
    } else {
        writeln!(
            out,
            "建议选项: 启用={}, 数量={}, history={}, thinking={}, 纠错预算={}",
            config.options.enabled,
            config.options.option_count,
            history,
            config.options.thinking_enabled,
            config.options.protocol_repair_attempts
        )?;
    }
    Ok(())
}

fn render_lanes(
    out: &mut impl Write,
    boundary: &nekos_contracts::persistence::Boundary,
    lanes: &[BackendConversation],
    context_windows: &std::collections::BTreeMap<(String, String), u64>,
) -> Result<()> {
    writeln!(out, "=== 后端物理会话状态 (lanes) ===")?;
    writeln!(
        out,
        "会话 {} · 提交 {} · 上下文修订 {}",
        boundary.session_id,
        boundary.head.as_deref().unwrap_or("开局"),
        boundary.context_revision
    )?;
    if lanes.is_empty() {
        writeln!(out, "  (暂无活跃后端物理会话)")?;
    }
    let now_unix = OffsetDateTime::now_utc().unix_timestamp();
    for lane in lanes {
        let input_display = match (
            lane.last_input_tokens,
            context_windows.get(&(lane.backend.clone(), lane.model.clone())),
        ) {
            (Some(tokens), Some(&window)) if window > 0 => format!(
                "{tokens}/{window} ({:.1}%)",
                nekos_inference::utilization_percent(tokens, window)
            ),
            (Some(tokens), _) => tokens.to_string(),
            (None, _) => "未知".to_owned(),
        };
        let idle_suffix = lane
            .last_used_at
            .filter(|&ts| ts > 0)
            .map_or_else(String::new, |ts| {
                format!(" idle={}", format_idle_age(ts, now_unix))
            });
        writeln!(
            out,
            "lane={} backend={} model={} state={} calls={} last_input_tokens={} compaction_gen={} anchor={} synced_turns={}{idle_suffix}",
            lane.authority.lane,
            lane.backend,
            lane.model,
            lane.state.as_str(),
            lane.calls,
            input_display,
            lane.compaction_generation,
            lane.anchor_entry_id.as_deref().map_or("-", short_id),
            lane.synced_entry_ids.len()
        )?;
    }
    Ok(())
}

fn format_idle_age(last_used_at: i64, now_unix: i64) -> String {
    let age_secs = now_unix.saturating_sub(last_used_at).max(0);
    if age_secs >= 3600 {
        format!("{}h{:02}m", age_secs / 3600, (age_secs % 3600) / 60)
    } else if age_secs >= 60 {
        format!("{}m{:02}s", age_secs / 60, age_secs % 60)
    } else {
        format!("{age_secs}s")
    }
}

pub(super) fn render_planning(
    out: &mut impl Write,
    state: &nekos::components::planning::state::PlanningState,
    action: Option<&PlanningAction>,
) -> Result<()> {
    match action {
        None => {
            writeln!(out, "=== 规划状态摘要 ===")?;
            writeln!(
                out,
                "时间水位: {}",
                state.through_time.as_deref().unwrap_or("-")
            )?;
            writeln!(
                out,
                "已观察回合: {}",
                state
                    .observed_through_turn_id
                    .as_deref()
                    .map_or("-", short_id)
            )?;
            writeln!(out, "背景人物数: {}", state.background.actors.len())?;
            if !state.background.actors.is_empty() {
                let overview = state
                    .background
                    .actors
                    .iter()
                    .map(|(name, a)| {
                        if a.location.is_empty() {
                            name.clone()
                        } else {
                            format!("{name}@{loc}", loc = a.location)
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                writeln!(out, "背景人物概况: {overview}")?;
            }
            writeln!(out, "独立关系数: {}", state.relationships.groups.len())?;
            if let Some(choice) = &state.relationships.choice {
                writeln!(
                    out,
                    "当前关系选择: {} & {} -> {} (回合 #{})",
                    choice.actor, choice.counterpart, choice.candidate_id, choice.turn
                )?;
            }
            if let Some(drama) = &state.drama {
                let active_activities = drama.activities.current_activities().count();
                let now = state.through_time.as_deref();
                let active_hooks = drama.creative.active_hook_count(now);
                let scheduled_hooks = drama.creative.scheduled_hook_count(now);
                let ready_established_hooks = drama
                    .creative
                    .hooks
                    .iter()
                    .filter(|h| {
                        matches!(
                            h.status,
                            nekos::components::planning::drama::events::HookStatus::Ready
                                | nekos::components::planning::drama::events::HookStatus::Established
                        )
                    })
                    .count();
                writeln!(out, "活跃活动数: {active_activities}")?;
                writeln!(
                    out,
                    "Drama: 方向数={}, 活跃伏笔数={}, 定时休眠伏笔数={}, 就绪/已确立钩子数={}",
                    drama.directions().count(),
                    active_hooks,
                    scheduled_hooks,
                    ready_established_hooks
                )?;
            } else {
                writeln!(out, "Drama: 未启用")?;
            }
        }
        Some(PlanningAction::Background) => {
            writeln!(out, "=== 背景事实状态 ===")?;
            if state.background.foreground.is_empty() {
                writeln!(out, "前台人物: (无)")?;
            } else {
                writeln!(out, "前台人物: {}", state.background.foreground.join(", "))?;
            }
            if state.background.actors.is_empty() {
                writeln!(out, "离屏人物: (无)")?;
            } else {
                writeln!(out, "离屏人物 ({}):", state.background.actors.len())?;
                for (name, actor) in &state.background.actors {
                    writeln!(
                        out,
                        "- {name}@{}（离屏自 {}，更新于 {}，历史 {} 条）：{}",
                        actor.location,
                        actor.offscreen_since,
                        actor.updated_at,
                        actor.prior_updates.len(),
                        actor.action
                    )?;
                }
            }
            writeln!(out, "{}", serde_json::to_string_pretty(&state.background)?)?;
        }
        Some(PlanningAction::Relationships) => {
            writeln!(
                out,
                "=== 独立关系状态 ===\n{}",
                serde_json::to_string_pretty(&state.relationships)?
            )?;
        }
        Some(PlanningAction::Json) => {
            writeln!(out, "{}", serde_json::to_string_pretty(state)?)?;
        }
    }
    Ok(())
}

pub(super) fn render_attempt(
    out: &mut impl Write,
    attempt: &CheckedGenerationAttempt,
    stages: &[GenerationStage],
    show_input: bool,
) -> Result<()> {
    let started = if attempt.created_at > 0 {
        OffsetDateTime::from_unix_timestamp(attempt.created_at)
            .ok()
            .and_then(|t| t.format(&Rfc3339).ok())
            .unwrap_or_else(|| attempt.created_at.to_string())
    } else {
        "-".to_string()
    };
    let elapsed_str = attempt.finished_at.map_or_else(
        || "-".to_string(),
        |f| format!("{}s", f.saturating_sub(attempt.created_at)),
    );
    writeln!(
        out,
        "attempt={} kind={} status={} request={} parent={} turn={} started={} elapsed={}",
        short_id(&attempt.id),
        attempt.kind,
        attempt.status,
        short_id(&attempt.request_id),
        attempt.parent_turn_id.as_deref().map_or("-", short_id),
        attempt.linked_turn_id.as_deref().map_or("-", short_id),
        started,
        elapsed_str
    )?;
    if let Some(error) = attempt.status.error() {
        writeln!(out, "error: {error}")?;
    }
    let usage = stages.iter().map(|s| &s.usage).sum::<Usage>();
    writeln!(
        out,
        "usage: input={} cached={} cache_write={} output={} visible={} reasoning={} total={}",
        usage.input_tokens,
        usage.cached_input_tokens,
        usage.cache_write_input_tokens,
        usage.output_tokens,
        usage.visible_output_tokens,
        usage.reasoning_tokens,
        usage.total_tokens
    )?;
    for stage in stages {
        print_stage_detail(out, stage, show_input)?;
    }
    Ok(())
}

fn render_history(
    out: &mut impl Write,
    entries: &[TranscriptTurn],
    attempts: &[Option<String>],
) -> Result<()> {
    for (entry, attempt) in entries.iter().zip(attempts.iter()) {
        let attempt_str = attempt.as_deref().map_or("-", short_id);
        writeln!(
            out,
            "\n[第 {} 轮 seq={} attempt={} 时间={}]\n玩家输入: {}\n{}",
            short_id(&entry.turn.id),
            entry.turn.turn_sequence,
            attempt_str,
            entry.turn.end_time,
            if entry.turn.user_input.is_empty() {
                "(继续)"
            } else {
                &entry.turn.user_input
            },
            entry.narrative
        )?;
    }
    Ok(())
}

fn render_turn(out: &mut impl Write, turn: &nekos::components::turns::CompletedTurn) -> Result<()> {
    writeln!(out, "\n{}", turn.narrative)?;
    writeln!(
        out,
        "\n[第 {} 轮 · 时间 {}]",
        short_id(&turn.turn_id),
        turn.end_time
    )?;
    Ok(())
}

fn render_context_warnings(err: &mut impl Write, warnings: &[ContextWarningNotice]) -> Result<()> {
    if warnings.is_empty() {
        return Ok(());
    }
    writeln!(
        err,
        "[上下文告警] 本次执行有 {} 个阶段接近模型上下文上限：",
        warnings.len()
    )?;
    for warning in warnings {
        writeln!(
            err,
            "  - {} ({}:{}): {} / {} tokens ({:.1}%，告警线 {}，错误线 {})",
            warning.stage,
            warning.backend,
            warning.model,
            warning.physical_input_tokens,
            warning.context_window,
            warning.utilization_percent(),
            warning.warn_tokens,
            warning.error_tokens,
        )?;
    }
    Ok(())
}
