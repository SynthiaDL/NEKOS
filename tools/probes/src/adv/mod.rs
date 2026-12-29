//! Production-aligned ADV background selection and portrait direction probe helpers.
mod boundary;
use boundary::read_recorded_json;
pub use boundary::{
    AdvFixture, Checked, CheckedTurn, ClientOverride, JobRecord, RecordedMetrics, RecordedOutput,
    RecordedScope, RepairRecord, RequestArtifact, TurnSummary,
};
use nekos::Result;
use nekos::components::adv::{
    Action, Binding, Camera, Catalog, Checked as AdvChecked, CheckedTrack, Cue, Decision,
    Direction, Job, Painting, Portraits, Protocol, Rejection, Selection, Timeline, Transition,
    line_dialogue, turn_pages,
};
use nekos::components::context::{StoryContext, TranscriptTurn, TurnContext};
use nekos::components::error::Error as ComponentError;
use nekos::config::Error as ConfigError;
use nekos_contracts::{
    Usage,
    persistence::{ArchivedTurn, Session},
};
use nekos_inference::types::{ModelOutput, StructuredRequest};
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    future::Future,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Debug, Clone, Serialize)]
pub struct StoryDocument {
    pub title: String,
    pub pages: Vec<StoryPage>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct StoryDirection {
    pub camera: Camera,
    pub cue: Cue,
    pub action: Option<Action>,
}

#[derive(Debug, Clone, Serialize)]
pub struct StoryPage {
    pub id: String,
    pub turn: usize,
    pub player: String,
    pub origin: &'static str,
    pub speaker: Option<String>,
    pub text: String,
    pub silent: bool,
    pub motion: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub staging: Option<Value>,
    pub background: Option<String>,
    pub transition: Option<Transition>,
    pub actors: Vec<StoryActor>,
    #[serde(flatten)]
    pub direction: Option<StoryDirection>,
}

#[derive(Debug, Clone, Serialize)]
pub struct StoryActor {
    pub id: String,
    pub src: String,
    pub x: u8,
    pub focus: bool,
    pub expression: Option<Value>,
}

#[derive(Debug, Clone)]
pub struct StoryBundle {
    pub story: StoryDocument,
    pub assets: BTreeMap<String, Vec<u8>>,
}

/// Prepared production ADV tasks for one turn on an [`AdvSession`].
pub struct PreparedTurn<'a> {
    pub selection: Selection<'a>,
    pub selection_request: StructuredRequest,
    pub direction: Option<(Direction, StructuredRequest)>,
}

/// Incremental ADV timeline and synthetic story context mirroring production progression.
pub struct AdvSession {
    timeline: Timeline,
    context: StoryContext,
}

impl AdvSession {
    pub fn new(catalog: Arc<Catalog>, fixture: &AdvFixture<Checked>) -> Self {
        Self {
            timeline: Timeline::new(catalog),
            context: StoryContext {
                session: Session {
                    id: "adv-probe".into(),
                    player_character: fixture.viewpoint().to_owned(),
                    scene_id: Some(fixture.scene().to_owned()),
                    fork_origin: None,
                    last_turn_id: None,
                    context_revision: 0,
                },
                transcript: Vec::new(),
                current_time: String::new(),
                scene_context: String::new(),
            },
        }
    }

    pub fn session_id(&self) -> &str {
        &self.context.session.id
    }

    pub fn timeline(&self) -> &Timeline {
        &self.timeline
    }

    pub fn prepare_turn<'a, C>(
        &'a self,
        turn: &'a CheckedTurn,
        request_id: &'a str,
        attempt_id: &'a str,
        binding: &'a Binding<C>,
    ) -> Result<PreparedTurn<'a>> {
        let turn_ctx = TurnContext::new(&self.context, turn.input(), request_id, attempt_id);
        let (selection, selection_request) =
            Selection::prepare(&self.timeline, &turn_ctx, turn.draft(), binding)?.ok_or_else(
                || {
                    ComponentError::InvalidModelOutput(format!(
                        "turn {} could not prepare ADV selection for scene {}",
                        turn.turn(),
                        self.context.session.scene_id.as_deref().unwrap_or("")
                    ))
                },
            )?;
        let direction = binding
            .direction()
            .map(|director| Direction::prepare(&self.timeline, &turn_ctx, turn.draft(), director));
        Ok(PreparedTurn {
            selection,
            selection_request,
            direction,
        })
    }

    pub fn commit_turn(&mut self, turn: &CheckedTurn, track: CheckedTrack) -> Result<String> {
        let turn_id = turn_id(turn.turn());
        let parent_turn_id = self.context.session.last_turn_id.clone();
        let turn_sequence = u64::try_from(turn.turn())?;
        self.timeline.insert(turn_id.clone(), track);
        self.context.session.last_turn_id = Some(turn_id.clone());
        self.context.transcript.push(TranscriptTurn {
            turn: ArchivedTurn {
                id: turn_id.clone(),
                session_id: self.context.session.id.clone(),
                parent_turn_id,
                request_id: format!("adv-probe-req-{}", turn.turn()),
                turn_sequence,
                user_input: turn.input().to_owned(),
                end_time: String::new(),
            },
            narrative: turn.draft().narrative.clone(),
        });
        Ok(turn_id)
    }
}

fn turn_id(turn: usize) -> String {
    format!("turn-{turn}")
}

/// Completed output of driving one production [`Protocol`] (initial call + optional repairs).
pub struct ProtocolOutcome {
    pub decision: Decision,
    pub final_value: Value,
    pub total_usage: Usage,
    pub last_metrics: RecordedMetrics,
    pub repairs: Vec<RepairRecord>,
}

impl ProtocolOutcome {
    pub fn into_recorded_output(self) -> (Decision, RecordedOutput, Usage, usize) {
        let repair_count = self.repairs.len();
        let repairs = (!self.repairs.is_empty()).then_some(self.repairs);
        let recorded = RecordedOutput {
            value: self.final_value,
            usage: Some(self.total_usage.clone()),
            metrics: Some(self.last_metrics),
            repairs,
        };
        (self.decision, recorded, self.total_usage, repair_count)
    }
}

/// Execute a production ADV [`Protocol`] loop against an async model call closure.
///
/// `ProtocolOutcome::final_value` uses [`Protocol::canonical_output`] so any direction shot edits
/// locked before an expression repair round are preserved for offline `--results` replay.
pub async fn drive_protocol<F, Fut>(
    mut protocol: Protocol<'_>,
    allow_repair: bool,
    mut call: F,
) -> Result<ProtocolOutcome>
where
    F: FnMut(StructuredRequest) -> Fut,
    Fut: Future<Output = Result<ModelOutput<Value>>>,
{
    let mut total_usage = Usage::ZERO;
    let mut repairs = Vec::new();
    loop {
        let response = call(protocol.request().clone()).await?;
        total_usage += &response.usage;
        let metrics = RecordedMetrics::from(&response.metrics);
        let raw = response.value;
        match protocol.accept(&raw) {
            Ok(decision) => {
                let final_value = protocol.canonical_output(raw);
                return Ok(ProtocolOutcome {
                    decision,
                    final_value,
                    total_usage,
                    last_metrics: metrics,
                    repairs,
                });
            }
            Err(Rejection { scope, error }) => {
                let scope = RecordedScope::from(scope);
                if !allow_repair {
                    return Err(error.context(format!(
                        "ADV {} validation failed with --no-repair",
                        scope.label()
                    )));
                }
                let round = protocol.round() + 1;
                let error_text = format!("{error:#}");
                protocol.correct(raw.clone(), error)?;
                repairs.push(RepairRecord {
                    round,
                    scope,
                    error: error_text,
                    rejected_output: raw,
                    usage: Some(response.usage),
                    metrics: Some(metrics),
                });
            }
        }
    }
}

pub fn collect_jobs(
    turn: usize,
    track: &CheckedTrack,
    painting: &Painting<AdvChecked>,
) -> Vec<JobRecord> {
    track
        .jobs()
        .map(|job| JobRecord {
            turn,
            id: job.id(),
            title: job.title().to_owned(),
            predicted: job.predicted(),
            image_url: Job::image_url(job.id()),
            prompt: painting.prompt(job),
        })
        .collect()
}

pub fn build_story(
    fixture: &AdvFixture<Checked>,
    timeline: &Timeline,
    catalog: &Catalog,
    portraits: Option<&Portraits>,
) -> Result<StoryBundle> {
    let title = fixture
        .title()
        .ok_or_else(|| {
            ComponentError::InvalidModelOutput(
                "fixture title is required when --emit-story is enabled".into(),
            )
        })?
        .to_owned();
    let mut pages: Vec<StoryPage> = Vec::new();
    let mut assets: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for turn in fixture.turns() {
        let track = timeline.get(&turn_id(turn.turn())).ok_or_else(|| {
            ComponentError::InvalidModelOutput(format!(
                "missing checked ADV track for turn {}",
                turn.turn()
            ))
        })?;
        let (backgrounds, transitions) =
            track
                .backgrounds()
                .zip(track.transitions())
                .ok_or_else(|| {
                    ComponentError::InvalidModelOutput(format!(
                        "turn {} ADV track has no selected backgrounds",
                        turn.turn()
                    ))
                })?;
        let mut frames = track.direction_frames();
        let (input_pages, raw_pages) = turn_pages(turn.input(), &turn.draft().narrative);
        if backgrounds.len() != raw_pages.len() {
            return Err(ComponentError::InvalidModelOutput(format!(
                "turn {} background count {} does not match page count {}",
                turn.turn(),
                backgrounds.len(),
                raw_pages.len()
            ))
            .into());
        }
        if let Some(frames) = &frames
            && frames.len() != raw_pages.len()
        {
            return Err(ComponentError::InvalidModelOutput(format!(
                "turn {} direction frame count {} does not match page count {}",
                turn.turn(),
                frames.len(),
                raw_pages.len()
            ))
            .into());
        }
        for (index, line) in raw_pages.iter().enumerate() {
            let is_input = index < input_pages;
            let (id, origin) = if is_input {
                (format!("{}-input-{index}", turn.turn()), "input")
            } else {
                (format!("{}-{}", turn.turn(), index - input_pages), "body")
            };
            let (speaker, text) = line_dialogue(line, is_input);
            let background = match backgrounds[index] {
                Some(url) => {
                    if let Some(bytes) = catalog.background(url) {
                        let filename = url.strip_prefix("/adv/").ok_or_else(|| {
                            ComponentError::InvalidModelOutput(format!(
                                "unexpected built-in background URL: {url}"
                            ))
                        })?;
                        assets
                            .entry(filename.to_owned())
                            .or_insert_with(|| bytes.to_vec());
                        Some(format!("./assets/{filename}"))
                    } else {
                        None
                    }
                }
                None => None,
            };
            let (motion, actors, direction, staging) = if let Some(frames) = &mut frames {
                let frame = frames.next().ok_or_else(|| {
                    ComponentError::InvalidModelOutput(format!(
                        "turn {} missing direction frame at page {}",
                        turn.turn(),
                        index + 1
                    ))
                })?;
                let motion = frame.story_motion();
                let slots = frame.actors();
                let mut actors = Vec::with_capacity(slots.len());
                for slot in slots {
                    let portrait_pack = portraits.ok_or_else(|| {
                        ComponentError::InvalidModelOutput(
                            "directed track requires loaded portraits for story export".into(),
                        )
                    })?;
                    let bytes = portrait_pack.get(slot.id()).ok_or_else(|| {
                        ComponentError::InvalidModelOutput(format!(
                            "missing portrait PNG for actor {}",
                            slot.id()
                        ))
                    })?;
                    let filename = format!("actor-{}.png", slot.id());
                    assets
                        .entry(filename.clone())
                        .or_insert_with(|| bytes.to_vec());
                    actors.push(StoryActor {
                        id: slot.id().to_owned(),
                        src: format!("./assets/{filename}"),
                        x: slot.x(),
                        focus: slot.focus(),
                        expression: slot.expression().map(serde_json::to_value).transpose()?,
                    });
                }
                (
                    motion,
                    actors,
                    Some(StoryDirection {
                        camera: frame.camera(),
                        cue: frame.cue(),
                        action: frame.action(),
                    }),
                    frame.staging().map(serde_json::to_value).transpose()?,
                )
            } else {
                ("cut", Vec::new(), None, None)
            };
            // Private images are absent from the standalone bundle. Never
            // animate a change to or from the resulting neutral frame.
            let transition = transitions[index].filter(|_| {
                background.is_some() && pages.last().is_some_and(|p| p.background.is_some())
            });
            pages.push(StoryPage {
                id,
                turn: turn.turn(),
                player: String::new(),
                origin,
                speaker: speaker.map(str::to_owned),
                text: text.to_owned(),
                silent: false,
                motion,
                background,
                transition,
                actors,
                direction,
                staging,
            });
        }
    }
    Ok(StoryBundle {
        story: StoryDocument { title, pages },
        assets,
    })
}

pub fn write_story(output_dir: &Path, bundle: &StoryBundle) -> Result<()> {
    let assets_dir = output_dir.join("assets");
    std::fs::create_dir_all(&assets_dir)?;
    for (filename, bytes) in &bundle.assets {
        std::fs::write(assets_dir.join(filename), bytes)?;
    }
    write_json_pretty(&output_dir.join("story.json"), &bundle.story)
}

pub fn ensure_output_dir_absent(output_dir: &Path) -> Result<()> {
    if output_dir.as_os_str().is_empty() {
        return Err(
            ConfigError::InvalidConfiguration("--output-dir must not be empty".into()).into(),
        );
    }
    if output_dir.symlink_metadata().is_ok() {
        return Err(ConfigError::InvalidConfiguration(format!(
            "output directory already exists: {}",
            output_dir.display()
        ))
        .into());
    }
    Ok(())
}

pub fn create_fresh_output_dir(output_dir: &Path) -> Result<PathBuf> {
    ensure_output_dir_absent(output_dir)?;
    if let Some(parent) = output_dir
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::create_dir(output_dir)?;
    let records_dir = output_dir.join("records");
    std::fs::create_dir(&records_dir)?;
    Ok(records_dir)
}

pub fn write_json_pretty<T: Serialize + ?Sized>(path: &Path, value: &T) -> Result<()> {
    std::fs::write(path, serde_json::to_string_pretty(value)?)?;
    Ok(())
}

pub fn write_request_artifacts(
    records_dir: &Path,
    turn: usize,
    stage: &str,
    request: &StructuredRequest,
) -> Result<(RequestArtifact, Value)> {
    let (artifact, input) = RequestArtifact::from_request(request)?;
    write_json_pretty(
        &records_dir.join(format!("{turn}.{stage}.request.json")),
        &artifact,
    )?;
    write_json_pretty(
        &records_dir.join(format!("{turn}.{stage}.input.json")),
        &input,
    )?;
    Ok((artifact, input))
}

pub fn write_output_artifact(
    records_dir: &Path,
    turn: usize,
    stage: &str,
    output: &RecordedOutput,
) -> Result<()> {
    write_json_pretty(
        &records_dir.join(format!("{turn}.{stage}.output.json")),
        output,
    )
}

/// Export the production ADV request(s) for a single-turn fixture without preparing any backend.
pub fn export_single_turn<C>(
    fixture: &AdvFixture<Checked>,
    catalog: Arc<Catalog>,
    binding: &Binding<C>,
    output_dir: &Path,
) -> Result<()> {
    if fixture.turns().len() != 1 {
        return Err(ConfigError::InvalidConfiguration(format!(
            "--export-only requires a single-turn fixture (got {} turns; later turns depend on prior Timeline state)",
            fixture.turns().len()
        ))
        .into());
    }
    ensure_output_dir_absent(output_dir)?;
    let session = AdvSession::new(catalog, fixture);
    let turn = &fixture.turns()[0];
    let req_id = format!("adv-probe-req-{}", turn.turn());
    let attempt_id = format!("adv-probe-attempt-{}", turn.turn());
    let prepared = session.prepare_turn(turn, &req_id, &attempt_id, binding)?;
    let (selection_req, selection_input) =
        RequestArtifact::from_request(&prepared.selection_request)?;
    let direction_artifacts = prepared
        .direction
        .as_ref()
        .map(|(_, req)| RequestArtifact::from_request(req))
        .transpose()?;
    let records_dir = create_fresh_output_dir(output_dir)?;
    write_json_pretty(
        &records_dir.join(format!("{}.selection.request.json", turn.turn())),
        &selection_req,
    )?;
    write_json_pretty(
        &records_dir.join(format!("{}.selection.input.json", turn.turn())),
        &selection_input,
    )?;
    if let Some((dir_req, dir_input)) = direction_artifacts {
        write_json_pretty(
            &records_dir.join(format!("{}.direction.request.json", turn.turn())),
            &dir_req,
        )?;
        write_json_pretty(
            &records_dir.join(format!("{}.direction.input.json", turn.turn())),
            &dir_input,
        )?;
    }
    Ok(())
}

pub fn resolve_results_dir(results_dir: &Path, first_turn: usize) -> Result<PathBuf> {
    if !results_dir.is_dir() {
        return Err(ConfigError::InvalidConfiguration(format!(
            "--results directory does not exist: {}",
            results_dir.display()
        ))
        .into());
    }
    let direct_input = results_dir.join(format!("{first_turn}.selection.input.json"));
    let nested = results_dir.join("records");
    if !direct_input.exists() && nested.is_dir() {
        Ok(nested)
    } else {
        Ok(results_dir.to_path_buf())
    }
}

struct BufferedTurnRecords {
    turn: usize,
    selection_request: RequestArtifact,
    selection_input: Value,
    selection_output: RecordedOutput,
    direction: Option<(RequestArtifact, Value, RecordedOutput)>,
}

/// Replay prior ADV records offline against current production preparation and validation.
pub fn replay_results<C>(
    fixture: &AdvFixture<Checked>,
    catalog: &Arc<Catalog>,
    binding: &Binding<C>,
    results_dir: &Path,
    output_dir: &Path,
    emit_story: bool,
) -> Result<Vec<TurnSummary>> {
    ensure_output_dir_absent(output_dir)?;
    let source_records = resolve_results_dir(results_dir, fixture.turns()[0].turn())?;
    let mut session = AdvSession::new(Arc::clone(catalog), fixture);
    let mut buffered = Vec::with_capacity(fixture.turns().len());
    let mut summaries = Vec::with_capacity(fixture.turns().len());
    let mut all_jobs = Vec::new();

    for turn in fixture.turns() {
        let turn_num = turn.turn();
        let req_id = format!("adv-probe-req-{turn_num}");
        let attempt_id = format!("adv-probe-attempt-{turn_num}");
        let prepared = session.prepare_turn(turn, &req_id, &attempt_id, binding)?;

        let (sel_req_artifact, sel_input) =
            RequestArtifact::from_request(&prepared.selection_request)?;
        let recorded_sel_input_path =
            source_records.join(format!("{turn_num}.selection.input.json"));
        let recorded_sel_input: Value = read_recorded_json(&recorded_sel_input_path)?;
        if recorded_sel_input != sel_input {
            return Err(ComponentError::InvalidModelOutput(format!(
                "turn {turn_num} selection input drift: recorded {} does not match newly prepared production payload",
                recorded_sel_input_path.display()
            ))
            .into());
        }
        let recorded_sel_output: RecordedOutput =
            read_recorded_json(&source_records.join(format!("{turn_num}.selection.output.json")))?;
        let mut sel_protocol = Protocol::selection(
            prepared.selection,
            prepared.selection_request,
            binding.repair(),
        );
        let (mut track, prediction_warning) = match sel_protocol.accept(&recorded_sel_output.value)
        {
            Ok(Decision::Background(track, warning)) => (track, warning),
            Ok(Decision::Foreground(_)) => unreachable!("selection protocol returns background"),
            Err(Rejection { error, .. }) => {
                return Err(error.context(format!(
                    "turn {turn_num} recorded selection output failed validation"
                )));
            }
        };

        let mut direction_records = None;
        let mut direction_repairs = None;
        let mut direction_usage = None;
        if let (Some((direction, dir_request)), Some(director)) =
            (prepared.direction, binding.direction())
        {
            let (dir_req_artifact, dir_input) = RequestArtifact::from_request(&dir_request)?;
            let recorded_dir_input_path =
                source_records.join(format!("{turn_num}.direction.input.json"));
            let recorded_dir_input: Value = read_recorded_json(&recorded_dir_input_path)?;
            if recorded_dir_input != dir_input {
                return Err(ComponentError::InvalidModelOutput(format!(
                    "turn {turn_num} direction input drift: recorded {} does not match newly prepared production payload",
                    recorded_dir_input_path.display()
                ))
                .into());
            }
            let recorded_dir_output: RecordedOutput = read_recorded_json(
                &source_records.join(format!("{turn_num}.direction.output.json")),
            )?;
            let mut dir_protocol = Protocol::direction(direction, dir_request, director.repair());
            let directed = match dir_protocol.accept(&recorded_dir_output.value) {
                Ok(Decision::Foreground(directed)) => directed,
                Ok(Decision::Background(_, _)) => {
                    unreachable!("direction protocol returns foreground")
                }
                Err(Rejection { error, .. }) => {
                    return Err(error.context(format!(
                        "turn {turn_num} recorded direction output failed validation"
                    )));
                }
            };
            directed.apply(&mut track);
            direction_repairs = recorded_dir_output
                .repairs
                .as_ref()
                .filter(|items| !items.is_empty())
                .map(Vec::len);
            direction_usage.clone_from(&recorded_dir_output.usage);
            direction_records = Some((dir_req_artifact, dir_input, recorded_dir_output));
        }

        let jobs = binding
            .painting()
            .map(|painting| collect_jobs(turn_num, &track, painting))
            .unwrap_or_default();
        all_jobs.extend(jobs.iter().cloned());
        let selection_repairs = recorded_sel_output
            .repairs
            .as_ref()
            .filter(|items| !items.is_empty())
            .map(Vec::len);
        summaries.push(TurnSummary {
            turn: turn_num,
            summary: track.summary(),
            track: track.details(),
            prediction_warning,
            jobs,
            selection_repairs,
            direction_repairs,
            selection_usage: recorded_sel_output.usage.clone(),
            direction_usage,
        });
        buffered.push(BufferedTurnRecords {
            turn: turn_num,
            selection_request: sel_req_artifact,
            selection_input: sel_input,
            selection_output: recorded_sel_output,
            direction: direction_records,
        });
        session.commit_turn(turn, track)?;
    }

    let story_bundle = if emit_story {
        Some(build_story(
            fixture,
            session.timeline(),
            catalog,
            binding
                .direction()
                .map(|director| director.portraits().as_ref()),
        )?)
    } else {
        None
    };

    let records_dir = create_fresh_output_dir(output_dir)?;
    for record in &buffered {
        write_json_pretty(
            &records_dir.join(format!("{}.selection.request.json", record.turn)),
            &record.selection_request,
        )?;
        write_json_pretty(
            &records_dir.join(format!("{}.selection.input.json", record.turn)),
            &record.selection_input,
        )?;
        write_output_artifact(
            &records_dir,
            record.turn,
            "selection",
            &record.selection_output,
        )?;
        if let Some((dir_req, dir_input, dir_out)) = &record.direction {
            write_json_pretty(
                &records_dir.join(format!("{}.direction.request.json", record.turn)),
                dir_req,
            )?;
            write_json_pretty(
                &records_dir.join(format!("{}.direction.input.json", record.turn)),
                dir_input,
            )?;
            write_output_artifact(&records_dir, record.turn, "direction", dir_out)?;
        }
    }
    write_json_pretty(&output_dir.join("summary.json"), &summaries)?;
    if binding.painting().is_some() {
        write_json_pretty(&output_dir.join("jobs.json"), &all_jobs)?;
    }
    if let Some(bundle) = &story_bundle {
        write_story(output_dir, bundle)?;
    }
    Ok(summaries)
}

#[cfg(test)]
mod tests;
