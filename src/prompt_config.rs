//! Function-owned prompt loading; every source is explicitly declared by that function.
use crate::{
    components::{planning::PlanningTask, review::client::AuditTask},
    config::{Error, Result},
};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};
pub type PlanningInstructions = BTreeMap<PlanningTask, String>;
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowConfig {
    pub max_revision_rounds: usize,
}
#[derive(Debug, Clone)]
pub struct PromptConfig {
    pub workflow: WorkflowConfig,
    pub drama_designer: Option<crate::domain::drama::DramaConfig>,
    pub planner: Option<PlannerPrompt>,
    pub writer: WriterPrompt,
    pub revision: WriterPrompt,
    pub corrector: CorrectorPrompt,
}
#[derive(Debug, Clone)]
pub struct PlannerPrompt {
    pub instructions: PlanningInstructions,
    pub characters: Vec<String>,
}
#[derive(Debug, Clone)]
pub struct WriterPrompt {
    pub instructions: String,
    pub expression_styles: Option<crate::domain::expression::ExpressionConfig>,
    pub options_enabled: bool,
    pub thinking_enabled: bool,
    pub revision_thought_signatures: bool,
    pub turn_reminder: Option<String>,
}
#[derive(Debug, Clone)]
pub struct CorrectorPrompt {
    pub voice_recognition: VoicePrompt,
    /// Instructions and input window owned only by Balance recognition.
    pub balance_instructions: String,
    pub balance_history_window: usize,
    pub voice_monitor: Option<crate::domain::voice_monitor::Config>,
    pub balance: Option<crate::domain::balance::Config>,
    pub audits: Vec<AuditPrompt>,
    pub verification: String,
    pub verification_instructions: String,
    pub verification_window: usize,
    pub verification_full_context: bool,
    pub revision_continuity: AuditPrompt,
}
#[derive(Debug, Clone)]
pub struct VoicePrompt {
    pub instructions: String,
    pub question: String,
}
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditPrompt {
    pub name: String,
    pub task: AuditTask,
    pub instructions: String,
    pub question: String,
    pub full_context: bool,
    pub history_window: usize,
}
impl CorrectorPrompt {
    pub fn continuity(&self) -> Result<&AuditPrompt> {
        let mut tasks = self
            .audits
            .iter()
            .filter(|p| p.task == AuditTask::Continuity);
        let task = tasks
            .next()
            .ok_or_else(|| Error::InvalidConfiguration("missing continuity audit task".into()))?;
        if tasks.next().is_some() {
            return Err(Error::InvalidConfiguration(
                "duplicate continuity audit task".into(),
            ));
        }
        Ok(task)
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPromptConfig {
    workflow: WorkflowConfig,
    version: u32,
    planner: RawPlanner,
    drama_designer: RawDrama,
    writer: RawWriter,
    revision: RawRevision,
    corrector: RawCorrector,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPlanner {
    enabled: bool,
    characters: Vec<String>,
    instructions_files: BTreeMap<PlanningTask, Vec<PathBuf>>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawWriter {
    instructions_files: Vec<PathBuf>,
    options_enabled: bool,
    thinking_enabled: bool,
    revision_thought_signatures: bool,
    turn_reminder_file: String,
    expression_styles: RawExpression,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawExpression {
    enabled: bool,
    shared_catalog_file: PathBuf,
    character_catalog_files: Vec<PathBuf>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawAudit {
    name: String,
    task: AuditTask,
    instructions_files: Vec<PathBuf>,
    question_file: PathBuf,
    history_window: HistoryWindow,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawInput {
    instructions_files: Vec<PathBuf>,
    history_window: usize,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawVerification {
    instructions_files: Vec<PathBuf>,
    question_file: PathBuf,
    history_window: HistoryWindow,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCorrector {
    voice_recognition: RawVoice,
    voice_monitor: crate::domain::voice_monitor::Config,
    balance: crate::domain::balance::RawConfig,
    balance_recognition: RawInput,
    audits: Vec<RawAudit>,
    verification: RawVerification,
    revision_continuity: RawAudit,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDrama {
    enabled: bool,
    catalog_file: PathBuf,
    characterizations_enabled: bool,
    characterization_catalog_file: PathBuf,

    event_designer: RawDesigner,
    intervention: RawIntervention,
    turn_pressure: f64,
    minute_cap: f64,
    minutes_per_pressure: f64,
    probability_divisor: f64,
    actor_history_window: usize,
    facet_history_window: usize,
    input_windows: BTreeMap<PlanningTask, usize>,
    cast_weights: [u32; 3],
}
fn read(base: &Path, path: &Path) -> Result<String> {
    std::fs::read_to_string(base.join(path)).map_err(|source| Error::ReadFile {
        path: base.join(path),
        source,
    })
}
fn instructions(base: &Path, paths: &[PathBuf]) -> Result<String> {
    if paths.is_empty() {
        return Err(Error::InvalidConfiguration(
            "instructions_files must not be empty".into(),
        ));
    }
    Ok(paths
        .iter()
        .map(|p| read(base, p))
        .collect::<Result<Vec<_>>>()?
        .join("\n\n"))
}
fn writer(base: &Path, r: RawWriter) -> Result<WriterPrompt> {
    Ok(WriterPrompt {
        instructions: instructions(base, &r.instructions_files)?,
        options_enabled: r.options_enabled,
        thinking_enabled: r.thinking_enabled,
        revision_thought_signatures: r.revision_thought_signatures,
        turn_reminder: if r.turn_reminder_file == "none" {
            None
        } else {
            Some(read(base, Path::new(&r.turn_reminder_file))?)
        },
        expression_styles: if r.expression_styles.enabled {
            Some(crate::domain::expression::ExpressionConfig::load(
                &base.join(r.expression_styles.shared_catalog_file),
                &r.expression_styles
                    .character_catalog_files
                    .into_iter()
                    .map(|p| base.join(p))
                    .collect::<Vec<_>>(),
            )?)
        } else {
            None
        },
    })
}
fn audit(base: &Path, r: RawAudit) -> Result<AuditPrompt> {
    Ok(AuditPrompt {
        name: r.name,
        task: r.task,
        instructions: instructions(base, &r.instructions_files)?,
        question: read(base, &r.question_file)?,
        full_context: r.history_window.resolve()?.0,
        history_window: r.history_window.resolve()?.1,
    })
}
impl PromptConfig {
    pub fn load(path: &Path) -> Result<Self> {
        Self::parse(
            &std::fs::read_to_string(path).map_err(|source| Error::ReadFile {
                path: path.into(),
                source,
            })?,
            path.parent().unwrap_or_else(|| Path::new(".")),
        )
    }
    pub fn parse(source: &str, base: &Path) -> Result<Self> {
        let r: RawPromptConfig = toml::from_str(source)?;
        if r.version != 17 {
            return Err(Error::InvalidConfiguration(format!(
                "unsupported prompt config version {}; only v17 is supported",
                r.version
            )));
        }
        let planner = if r.planner.enabled {
            let unique: std::collections::BTreeSet<_> = r.planner.characters.iter().collect();
            if unique.is_empty()
                || unique.len() != r.planner.characters.len()
                || unique.iter().any(|c| c.trim().is_empty())
            {
                return Err(Error::InvalidConfiguration(
                    "planner.characters requires unique nonempty names".into(),
                ));
            }
            let mut loaded = BTreeMap::new();
            for task in [
                PlanningTask::Background,
                PlanningTask::Persona,
                PlanningTask::Interaction,
                PlanningTask::Events,
                PlanningTask::Metrics,
                PlanningTask::Characterizations,
            ] {
                let files = r.planner.instructions_files.get(&task).ok_or_else(|| {
                    Error::InvalidConfiguration(format!("missing instructions for {task:?}"))
                })?;
                loaded.insert(task, instructions(base, files)?);
            }
            Some(PlannerPrompt {
                instructions: loaded,
                characters: r.planner.characters,
            })
        } else {
            None
        };
        let config = drama(base, r.drama_designer)?;
        if let Some(p) = &planner {
            config.validate(&p.characters)?;
        } else if config.enabled {
            return Err(Error::InvalidConfiguration(
                "enabled drama requires planner".into(),
            ));
        }
        let c = r.corrector;
        let loaded = Self {
            workflow: r.workflow,
            writer: writer(base, r.writer)?,
            revision: revision(base, &r.revision)?,
            planner,
            drama_designer: if config.enabled || r.planner.enabled {
                Some(config)
            } else {
                None
            },
            corrector: CorrectorPrompt {
                voice_recognition: VoicePrompt {
                    instructions: instructions(base, &c.voice_recognition.instructions_files)?,
                    question: read(base, &c.voice_recognition.question_file)?,
                },
                balance_instructions: instructions(
                    base,
                    &c.balance_recognition.instructions_files,
                )?,
                balance_history_window: c.balance_recognition.history_window,
                voice_monitor: if c.voice_monitor.enabled {
                    Some(c.voice_monitor)
                } else {
                    None
                },
                balance: crate::domain::balance::Config::load(base, &c.balance)?,
                audits: c
                    .audits
                    .into_iter()
                    .map(|a| audit(base, a))
                    .collect::<Result<_>>()?,
                verification: read(base, &c.verification.question_file)?,
                verification_instructions: instructions(base, &c.verification.instructions_files)?,
                verification_window: c.verification.history_window.resolve()?.1,
                verification_full_context: c.verification.history_window.resolve()?.0,
                revision_continuity: audit(base, c.revision_continuity)?,
            },
        };
        loaded.validate()?;
        Ok(loaded)
    }
    pub fn validate(&self) -> Result<()> {
        if self.workflow.max_revision_rounds == 0 || self.workflow.max_revision_rounds > 10 {
            return Err(Error::InvalidConfiguration(
                "max_revision_rounds must be in 1..10".into(),
            ));
        }
        self.corrector.continuity()?;
        let mut names = std::collections::BTreeSet::new();
        for a in self
            .corrector
            .audits
            .iter()
            .chain([&self.corrector.revision_continuity])
        {
            if a.name.trim().is_empty()
                || a.instructions.trim().is_empty()
                || a.question.trim().is_empty()
                || (!a.full_context && a.history_window == 0)
            {
                return Err(Error::InvalidConfiguration(
                    "audit requires instructions, question, name and positive history_window"
                        .into(),
                ));
            }
        }
        for a in &self.corrector.audits {
            if !names.insert(&a.name) {
                return Err(Error::InvalidConfiguration("duplicate audit name".into()));
            }
        }
        if self.corrector.revision_continuity.task != AuditTask::Continuity {
            return Err(Error::InvalidConfiguration(
                "revision continuity must declare continuity task".into(),
            ));
        }
        if let Some(v) = &self.corrector.voice_monitor {
            v.validate()?;
        }
        for w in [&self.writer, &self.revision] {
            if w.instructions.trim().is_empty() {
                return Err(Error::InvalidConfiguration(
                    "writer instructions must not be empty".into(),
                ));
            }
            if let (Some(styles), Some(p)) = (&w.expression_styles, &self.planner) {
                styles.validate_actors(&p.characters)?;
            }
        }
        if self.corrector.balance_instructions.trim().is_empty()
            || self.corrector.verification_instructions.trim().is_empty()
            || self.corrector.verification.trim().is_empty()
            || self.corrector.balance_history_window == 0
            || (!self.corrector.verification_full_context
                && self.corrector.verification_window == 0)
        {
            return Err(Error::InvalidConfiguration(
                "review functions require instructions and positive windows".into(),
            ));
        }
        Ok(())
    }
}
pub fn render_player_character(instructions: &str, player_character: &str) -> String {
    instructions.replace("{{PLAYER_CHARACTER}}", player_character.trim())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCreative {
    candidate_count: usize,
    recent_events: usize,
    history_window: usize,
    timeout_seconds: u64,
    instructions_files: Vec<PathBuf>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDesigner {
    opening_review_enabled: bool,
    opening: RawCreative,
    setups: RawCreative,
    payoff: RawCreative,
    review: RawCreative,
    revision: RawCreative,
}
fn creative(
    base: &Path,
    r: &RawCreative,
) -> Result<crate::domain::drama::events::CreativeFunction> {
    Ok(crate::domain::drama::events::CreativeFunction {
        candidate_count: r.candidate_count,
        recent_events: r.recent_events,
        history_window: r.history_window,
        timeout_seconds: r.timeout_seconds,
        instructions: instructions(base, &r.instructions_files)?,
    })
}
fn designer(base: &Path, r: &RawDesigner) -> Result<crate::domain::drama::events::DesignerConfig> {
    Ok(crate::domain::drama::events::DesignerConfig {
        opening_review_enabled: r.opening_review_enabled,
        opening: creative(base, &r.opening)?,
        setups: creative(base, &r.setups)?,
        payoff: creative(base, &r.payoff)?,
        review: creative(base, &r.review)?,
        revision: creative(base, &r.revision)?,
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCoupling {
    enabled: bool,
    verbal_facets: Vec<String>,
    instructions_files: Vec<PathBuf>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawIntervention {
    activity_coupling: RawCoupling,
    diversity: crate::domain::drama::DiversityConfig,
    window: usize,
    minimum_samples: usize,
    persona_pressure: f64,
    cooldown_turns: usize,
    activity_time: crate::domain::drama::time::ActivityTimeConfig,
    max_direction_actors: usize,
    sampling_seed: String,
    co_observe_permille: u64,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum HistoryWindow {
    Mode(String),
    Recent(usize),
}
impl HistoryWindow {
    fn resolve(&self) -> Result<(bool, usize)> {
        match self {
            Self::Mode(s) if s == "full" => Ok((true, 0)),
            Self::Recent(n) if *n > 0 && *n <= 1000 => Ok((false, *n)),
            _ => Err(Error::InvalidConfiguration(
                "history_window must be full or a number in 1..1000".into(),
            )),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRevision {
    instructions_files: Vec<PathBuf>,
    options_enabled: bool,
    thinking_enabled: bool,
    revision_thought_signatures: bool,
    turn_reminder_file: String,
}
fn revision(base: &Path, r: &RawRevision) -> Result<WriterPrompt> {
    Ok(WriterPrompt {
        instructions: instructions(base, &r.instructions_files)?,
        options_enabled: r.options_enabled,
        thinking_enabled: r.thinking_enabled,
        revision_thought_signatures: r.revision_thought_signatures,
        turn_reminder: if r.turn_reminder_file == "none" {
            None
        } else {
            Some(read(base, Path::new(&r.turn_reminder_file))?)
        },
        expression_styles: None,
    })
}

fn drama(base: &Path, d: RawDrama) -> Result<crate::domain::drama::DramaConfig> {
    let v = d.intervention;
    let intervention = crate::domain::drama::InterventionConfig {
        activity_coupling: crate::domain::drama::ActivityCouplingConfig {
            enabled: v.activity_coupling.enabled,
            verbal_facets: v.activity_coupling.verbal_facets,
            instructions: instructions(base, &v.activity_coupling.instructions_files)?,
        },
        diversity: v.diversity,
        window: v.window,
        minimum_samples: v.minimum_samples,
        persona_pressure: v.persona_pressure,
        cooldown_turns: v.cooldown_turns,
        activity_time: v.activity_time,
        max_direction_actors: v.max_direction_actors,
        sampling_seed: if v.sampling_seed == "branch" {
            None
        } else {
            Some(v.sampling_seed)
        },
        co_observe_permille: v.co_observe_permille,
    };
    Ok(crate::domain::drama::DramaConfig {
        characterizations: crate::domain::characterization::Config {
            enabled: d.characterizations_enabled,
            candidates: serde_json::from_str(&read(base, &d.characterization_catalog_file)?)?,
        },
        event_designer: designer(base, &d.event_designer)?,
        intervention,
        enabled: d.enabled,
        facets: serde_json::from_str(&read(base, &d.catalog_file)?)?,
        turn_pressure: d.turn_pressure,
        minute_cap: d.minute_cap,
        minutes_per_pressure: d.minutes_per_pressure,
        probability_divisor: d.probability_divisor,
        actor_history_window: d.actor_history_window,
        facet_history_window: d.facet_history_window,
        input_windows: d.input_windows,
        cast_weights: d.cast_weights,
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawVoice {
    instructions_files: Vec<PathBuf>,
    question_file: PathBuf,
}
