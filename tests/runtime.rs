use std::{
    collections::VecDeque,
    future::Future,
    sync::{Arc, Mutex},
};

use time::{Duration, OffsetDateTime, format_description::well_known::Rfc3339};
use tokio::sync::Barrier;

use nekos::{
    Error, Result,
    model_client::{
        CacheOutput, CorrectorClient, ModelMetrics, ModelOutput, WriterCacheMode, WriterClient,
    },
    orchestrator::Orchestrator,
    prompt_config::{AuditPrompt, CorrectorPrompt, PromptConfig, WriterPrompt},
    runtime_types::{AuditResult, TurnDraft, Usage, VerificationResult, WriterContent},
    scene_file::SceneFile,
    storage::Storage,
};

#[derive(Clone)]
struct FakeWriter {
    drafts: Arc<Mutex<VecDeque<Result<TurnDraft>>>>,
    writes: Arc<Mutex<Vec<String>>>,
    histories: Arc<Mutex<Vec<Vec<WriterContent>>>>,
    cache_creations: Arc<Mutex<usize>>,
    cache_failure: Arc<Mutex<Option<String>>>,
    cache_mode: WriterCacheMode,
    ready: Option<Arc<Barrier>>,
}

impl FakeWriter {
    fn new(drafts: Vec<Result<TurnDraft>>) -> Self {
        Self {
            drafts: Arc::new(Mutex::new(drafts.into())),
            writes: Arc::new(Mutex::new(Vec::new())),
            histories: Arc::new(Mutex::new(Vec::new())),
            cache_creations: Arc::new(Mutex::new(0)),
            cache_failure: Arc::new(Mutex::new(None)),
            cache_mode: WriterCacheMode::Explicit,
            ready: None,
        }
    }

    fn successful(count: usize) -> Self {
        Self::new(
            (0..count)
                .map(|_| Ok(draft(1, "巧克力：主人，欢迎回来！")))
                .collect(),
        )
    }

    fn concurrent(ready: Arc<Barrier>) -> Self {
        let mut writer = Self::successful(1);
        writer.ready = Some(ready);
        writer
    }

    fn with_cache_failure(mut self, message: &str) -> Self {
        self.cache_failure = Arc::new(Mutex::new(Some(message.to_owned())));
        self
    }

    fn inline(mut self) -> Self {
        self.cache_mode = WriterCacheMode::Inline;
        self
    }
}

impl WriterClient for FakeWriter {
    fn model_name(&self) -> &'static str {
        "fake-writer"
    }

    fn backend_name(&self) -> &'static str {
        if self.cache_mode == WriterCacheMode::Inline {
            "openrouter"
        } else {
            "gemini"
        }
    }

    fn cache_mode(&self) -> WriterCacheMode {
        self.cache_mode
    }

    fn create_cache(
        &self,
        _: &str,
        _: &[WriterContent],
        _: &str,
        _: u64,
    ) -> impl Future<Output = Result<CacheOutput>> + Send {
        let creations = self.cache_creations.clone();
        let failure = self.cache_failure.clone();
        async move {
            let mut count = creations.lock().unwrap();
            *count += 1;
            if let Some(message) = failure.lock().unwrap().as_ref() {
                return Err(Error::Api {
                    status: 400,
                    message: message.clone(),
                    retry_after: None,
                });
            }
            Ok(CacheOutput {
                name: format!("cachedContents/fake-{}-{count}", uuid::Uuid::now_v7()),
                expires_at: future_time(),
                cached_tokens: 5000,
            })
        }
    }

    fn renew_cache(
        &self,
        cache_name: &str,
        _: u64,
    ) -> impl Future<Output = Result<CacheOutput>> + Send {
        std::future::ready(Ok(CacheOutput {
            name: cache_name.to_owned(),
            expires_at: future_time(),
            cached_tokens: 5000,
        }))
    }

    fn count_tokens(&self, _: &[WriterContent]) -> impl Future<Output = Result<u64>> + Send {
        std::future::ready(Ok(10))
    }

    fn write(
        &self,
        _: &str,
        history: &[WriterContent],
        input: &str,
        _: Option<&str>,
        _: bool,
        _: bool,
    ) -> impl Future<Output = Result<ModelOutput<TurnDraft>>> + Send {
        let drafts = self.drafts.clone();
        let writes = self.writes.clone();
        let histories = self.histories.clone();
        let ready = self.ready.clone();
        let input = input.to_owned();
        let history = history.to_vec();
        async move {
            writes.lock().unwrap().push(input);
            histories.lock().unwrap().push(history);
            if let Some(ready) = ready {
                ready.wait().await;
            }
            drafts
                .lock()
                .unwrap()
                .pop_front()
                .expect("missing fake writer result")
                .map(|draft| {
                    let response = WriterContent {
                        role: "model".into(),
                        parts: vec![serde_json::json!({
                            "text": serde_json::to_string(&draft).unwrap(),
                            "thoughtSignature": format!("signature:{}", draft.narrative)
                        })],
                    };
                    let mut output = output(draft);
                    output.response = Some(response);
                    output
                })
        }
    }
}

#[derive(Clone)]
struct FakeCorrector {
    audits: Arc<Mutex<VecDeque<Result<AuditResult>>>>,
    verification: Arc<Mutex<VecDeque<Result<VerificationResult>>>>,
}

impl FakeCorrector {
    fn passing(turns: usize) -> Self {
        Self {
            audits: Arc::new(Mutex::new(
                (0..turns * 6)
                    .map(|_| {
                        Ok(AuditResult {
                            requires_revision: false,
                            review: "通过。".into(),
                            elapsed_minutes: Some(1),
                        })
                    })
                    .collect(),
            )),
            verification: Arc::new(Mutex::new(VecDeque::new())),
        }
    }
}

impl CorrectorClient for FakeCorrector {
    fn model_name(&self) -> &'static str {
        "fake-corrector"
    }

    fn audit(
        &self,
        _: &str,
        _: &str,
        _: &str,
        _: &str,
        _: &str,
    ) -> impl Future<Output = Result<ModelOutput<AuditResult>>> + Send {
        let audits = self.audits.clone();
        async move {
            audits
                .lock()
                .unwrap()
                .pop_front()
                .expect("missing fake audit")
                .map(output)
        }
    }

    fn verify(
        &self,
        _: &str,
        _: &str,
        _: &str,
        _: &str,
        _: &str,
    ) -> impl Future<Output = Result<ModelOutput<VerificationResult>>> + Send {
        let verification = self.verification.clone();
        async move {
            verification
                .lock()
                .unwrap()
                .pop_front()
                .expect("missing fake verification")
                .map(output)
        }
    }
}

fn prompts() -> PromptConfig {
    PromptConfig {
        drama_designer: None,
        director: None,
        writer: WriterPrompt {
            instructions: "writer style".into(),
            options_enabled: false,
            thinking_enabled: true,
            revision_thought_signatures: true,
        },
        corrector: CorrectorPrompt {
            instructions: "critic".into(),
            audits: (0..4)
                .map(|index| AuditPrompt {
                    name: format!("audit_{index}"),
                    question: format!("question {index}"),
                    full_context: index == 0,
                })
                .collect(),
            sliding_window_turns: 5,
            verification: "verify".into(),
        },
    }
}

fn prompts_with_audit_count(count: usize) -> PromptConfig {
    let mut prompts = prompts();
    prompts.corrector.audits = (0..count)
        .map(|index| AuditPrompt {
            name: format!("audit_{index}"),
            question: format!("question {index}"),
            full_context: index == 0,
        })
        .collect();
    prompts
}

#[derive(Clone, Default)]
struct FakeDirector {
    inputs: Arc<Mutex<Vec<String>>>,
    fail: bool,
}

impl nekos::sequence::SequenceDirectorClient for FakeDirector {
    fn model_name(&self) -> &'static str {
        "fake-director"
    }
    fn backend_name(&self) -> &'static str {
        "fake"
    }
    fn direct<'a>(
        &'a self,
        _: &'a str,
        input: &'a str,
    ) -> std::pin::Pin<
        Box<dyn Future<Output = Result<ModelOutput<nekos::sequence::DirectorResult>>> + Send + 'a>,
    > {
        Box::pin(async move {
            self.inputs.lock().unwrap().push(input.to_owned());
            if self.fail {
                return Err(Error::InvalidModelOutput("director failed".into()));
            }
            let data: serde_json::Value = serde_json::from_str(input).unwrap();
            let state: nekos::sequence::SequenceState =
                serde_json::from_value(data["sequence_state"].clone()).unwrap();
            let mut result: nekos::sequence::DirectorResult =
                serde_json::from_str(include_str!("fixtures/sequence-start.json")).unwrap();
            if let Some(mut proposal) = state.active {
                proposal.revision += 1;
                result.decision = nekos::sequence::Decision::Continue;
                result.sequence_proposal = Some(proposal);
            }
            Ok(output(result))
        })
    }
}

fn sequence_prompts() -> PromptConfig {
    let mut p = prompts();
    p.director = Some(nekos::prompt_config::DirectorPrompt {
        instructions: "director".into(),
        activity_catalog: None,
    });
    p
}

#[derive(Clone, Default)]
struct FakeActivityPlanner {
    calls: Arc<Mutex<Vec<String>>>,
    invalid_remaining: Arc<Mutex<usize>>,
    jump_minutes: i64,
    focus: bool,
}

impl nekos::activity_planner::ActivityPlannerClient for FakeActivityPlanner {
    fn model_name(&self) -> &'static str {
        "fake-activities"
    }
    fn backend_name(&self) -> &'static str {
        "fake"
    }
    #[allow(clippy::too_many_lines)]
    fn plan<'a>(
        &'a self,
        _: &'a str,
        input: &'a str,
    ) -> std::pin::Pin<
        Box<
            dyn Future<Output = Result<ModelOutput<nekos::activity_planner::PlannerOutput>>>
                + Send
                + 'a,
        >,
    > {
        Box::pin(async move {
            use nekos::{activities::*, activity_planner::*};
            self.calls.lock().unwrap().push(input.into());
            let request: serde_json::Value = serde_json::from_str(input).unwrap();
            if request["protocol"] == "background-v10" {
                use nekos::drama::*;
                let state: InterventionState =
                    serde_json::from_value(request["drama"]["state"].clone()).unwrap();
                let assessment = InterventionAssessment {
                    metrics: (request["drama"]["metrics_ready"] == true).then_some(Metrics {
                        expression: Repetition::MostlyRepeating,
                        persona_facets: Repetition::MostlyRepeating,
                        interaction_topology: Repetition::MostlyRepeating,
                        scene_focus: Repetition::MostlyRepeating,
                    }),
                    reviews: state
                        .directions()
                        .map(|d| Review {
                            episode_id: d.episode.id.clone(),
                            status: d.episode.status.clone(),
                            evidence: d
                                .episode
                                .selections
                                .iter()
                                .map(|s| Evidence {
                                    actor: s.actor.clone(),
                                    facet_id: s.facet.id.clone(),
                                    realized: false,
                                    turn: None,
                                    observation: "pending".into(),
                                })
                                .collect(),
                            established_interaction: String::new(),
                            reason: "pending".into(),
                        })
                        .collect(),
                    eligibility: request["characters"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|a| Eligibility {
                            actor: a.as_str().unwrap().into(),
                            available: true,
                            perception_basis: "present".into(),
                            exclusions: vec![],
                        })
                        .collect(),
                    modes: [
                        Mode::Branch,
                        Mode::Insert,
                        Mode::Interrupt,
                        Mode::NaturalTransition,
                    ]
                    .map(|mode| ModeEligibility {
                        mode,
                        available: true,
                        exclusion_reason: None,
                    })
                    .to_vec(),
                    block_new_reason: None,
                };
                let batches: Vec<_> = request["drama"]["appearance_turns"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|t| AppearanceBatch {
                        turn: t["turn"].as_u64().unwrap() as usize,
                        facets: vec![],
                    })
                    .collect();
                let result=serde_json::from_value(serde_json::json!({"background_pipeline":{
                    "background":{"target_time":request["committed_time"],"foreground":request["characters"],"updates":[],"visible":[]},
                    "drama":assessment,"appearances":batches
                }})).unwrap();
                return Ok(output(result));
            }
            let phase: Phase = serde_json::from_value(request["phase"].clone()).unwrap();
            let at = request["at"].as_str().unwrap().to_owned();
            let state: ActivityState = serde_json::from_value(request["state"].clone()).unwrap();
            let next = (nekos::activities::timestamp(&at).unwrap()
                + Duration::hours(1)
                + Duration::minutes(self.jump_minutes))
            .format(&Rfc3339)
            .unwrap();
            let mut changes = vec![];
            if request["initializing"] == true {
                for actor in request["catalog"]["characters"].as_array().unwrap() {
                    let actor = actor.as_str().unwrap();
                    changes.push(ActivityChange {
                        activity: Activity {
                            id: format!("sleep-{actor}"),
                            participants: vec![Participation {
                                actor: actor.into(),
                                draw_id: None,
                                released_at: None,
                            }],
                            status: ActivityStatus::Active,
                            location: "卧室".into(),
                            goal: "睡觉".into(),
                            phase: "睡眠".into(),
                            started_at: at.clone(),
                            next_check_at: next.clone(),
                            completion_condition: "睡醒".into(),
                            interruption_condition: "被叫醒".into(),
                            player_dependency: None,
                            continuation: "醒来后再选".into(),
                        },
                        reason: "继承睡眠".into(),
                    });
                }
            }
            if phase == Phase::Tick {
                for mut activity in state.due(&at).unwrap().into_iter().cloned() {
                    activity.next_check_at.clone_from(&next);
                    changes.push(ActivityChange {
                        activity,
                        reason: "继续睡".into(),
                    });
                }
            }
            let mut value = PlannerOutput {
                background_pipeline: None,
                observed_activities: vec![],
                phase: phase.clone(),
                reason: "test".into(),
                target_time: (matches!(phase, Phase::Reconcile | Phase::Update)).then(|| {
                    (nekos::activities::timestamp(request["committed_time"].as_str().unwrap())
                        .unwrap()
                        + Duration::minutes(self.jump_minutes))
                    .format(&Rfc3339)
                    .unwrap()
                }),
                delta: (phase != Phase::View).then(|| ActivityDelta {
                    at: at.clone(),
                    changes,
                    events: vec![],
                }),
                eligibility: vec![],
                view: (phase == Phase::View
                    || phase == Phase::Arrive
                    || (phase == Phase::Update && self.jump_minutes == 0))
                    .then(|| WriterView {
                        drama_v2: None,
                        drama: None,
                        current_time: at,
                        visible_activities: vec![],
                        visible_event_ids: vec![],
                        opportunities: vec![],
                        player_boundary: "不代写玩家".into(),
                        response_obligations: vec![],
                        foreground_candidates: if self.focus {
                            vec![ForegroundCandidate {
                                actor: "香草".into(),
                                targets: vec![],
                                activity_id: Some("sleep-香草".into()),
                                intent: "翻身睡舒服一点".into(),
                                appraisal: "当前姿势不舒服".into(),
                                action: "翻身调整睡姿".into(),
                                topology_change: "自己的行动而非点评".into(),
                                perception_basis: "当前就在卧室".into(),
                            }]
                        } else {
                            vec![]
                        },
                    }),
            };
            if request["drama_designer"]["enabled"] == true
                && let Some(view) = value.view.as_mut()
            {
                use nekos::drama::{Assessment, Eligibility, Evidence, Review};
                view.foreground_candidates.clear();
                view.drama = Some(Assessment {
                    review: state
                        .drama
                        .as_ref()
                        .and_then(|s| s.current.as_ref())
                        .map(|e| Review {
                            episode_id: e.id.clone(),
                            status: e.status.clone(),
                            evidence: e
                                .selections
                                .iter()
                                .map(|s| Evidence {
                                    actor: s.actor.clone(),
                                    facet_id: s.facet.id.clone(),
                                    realized: false,
                                    turn: None,
                                    observation: "尚未演出".into(),
                                })
                                .collect(),
                            established_interaction: String::new(),
                            reason: "继续未演出方向".into(),
                        }),
                    eligibility: request["catalog"]["characters"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|a| Eligibility {
                            actor: a.as_str().unwrap().into(),
                            available: a == "香草",
                            perception_basis: "测试现场".into(),
                            exclusions: vec![],
                        })
                        .collect(),
                    block_new_reason: None,
                });
            }
            if request["drama_designer"]["version"] == 9
                && request["drama_designer"]["enabled"] == true
                && let Some(view) = value.view.as_mut()
            {
                use nekos::drama::{
                    Evidence, InterventionAssessment, Metrics, Mode, ModeEligibility, Repetition,
                    Review,
                };
                let eligibility = view.drama.take().unwrap().eligibility;
                view.drama_v2 = Some(InterventionAssessment {
                    metrics: (request["drama_designer"]["metrics_ready"] == true).then_some(
                        Metrics {
                            expression: Repetition::MostlyRepeating,
                            persona_facets: Repetition::MostlyRepeating,
                            interaction_topology: Repetition::MostlyRepeating,
                            scene_focus: Repetition::MostlyRepeating,
                        },
                    ),
                    reviews: state
                        .drama_v2
                        .as_ref()
                        .unwrap()
                        .directions()
                        .map(|d| Review {
                            episode_id: d.episode.id.clone(),
                            status: d.episode.status.clone(),
                            evidence: d
                                .episode
                                .selections
                                .iter()
                                .map(|s| Evidence {
                                    actor: s.actor.clone(),
                                    facet_id: s.facet.id.clone(),
                                    realized: false,
                                    turn: None,
                                    observation: "pending".into(),
                                })
                                .collect(),
                            established_interaction: String::new(),
                            reason: "pending".into(),
                        })
                        .collect(),
                    eligibility,
                    modes: [
                        Mode::Branch,
                        Mode::Insert,
                        Mode::Interrupt,
                        Mode::NaturalTransition,
                    ]
                    .map(|mode| ModeEligibility {
                        mode,
                        available: mode != Mode::NaturalTransition,
                        exclusion_reason: (mode == Mode::NaturalTransition)
                            .then(|| "player has an unresolved choice".into()),
                    })
                    .to_vec(),
                    block_new_reason: None,
                });
            }
            let mut remaining = self.invalid_remaining.lock().unwrap();
            if *remaining > 0 {
                *remaining -= 1;
                value.target_time = None;
            }
            Ok(output(value))
        })
    }
}

fn activity_prompts() -> PromptConfig {
    let mut p = prompts();
    p.director = Some(nekos::prompt_config::DirectorPrompt {
        instructions: "activities".into(),
        activity_catalog: Some(
            serde_json::from_str(include_str!("../prompts/activity-motives.json")).unwrap(),
        ),
    });
    p
}

fn drama_prompts() -> PromptConfig {
    let mut p = activity_prompts();
    let mut d = PromptConfig::load(std::path::Path::new("prompts.toml"))
        .unwrap()
        .drama_designer
        .unwrap();
    d.max_probability = 1.0;
    d.intervention = None;
    d.probability_divisor = 10.0;
    d.turn_pressure = 10.0;
    p.drama_designer = Some(d);
    p
}

#[tokio::test]
#[allow(clippy::similar_names)]
async fn drama_failure_replay_atomic_snapshot_and_fork() {
    drama_snapshot_replay(false).await;
}

#[tokio::test]
async fn v9_failure_replay_atomic_snapshot_and_fork() {
    drama_snapshot_replay(true).await;
}

#[tokio::test]
async fn v10_failure_replay_atomic_snapshot_and_fork() {
    let mut p = replay_prompts(true);
    p.drama_designer
        .as_mut()
        .unwrap()
        .intervention
        .as_mut()
        .unwrap()
        .diversity = Some(nekos::drama::DiversityConfig::default());
    drama_snapshot_replay_config(p, true).await;
}

#[tokio::test]
async fn v9_four_commits_update_metrics_without_extra_calls_and_allow_pending_roll() {
    let (_dir, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "大家在卧室", "嘉祥")
        .await
        .unwrap();
    let planner = FakeActivityPlanner::default();
    let calls = planner.calls.clone();
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(4),
        FakeCorrector::passing(4),
        replay_prompts(true),
    )
    .with_activity_planner(Arc::new(planner));
    for n in 1..=4 {
        runtime
            .run_turn(&session.id, "", Some(&format!("v9-cooldown-{n}")))
            .await
            .unwrap();
        let state = storage
            .activity_state(&storage.get_session(&session.id).await.unwrap())
            .await
            .unwrap()
            .drama_v2
            .unwrap();
        assert_eq!(state.history.len(), if n == 4 { 2 } else { 1 });
        assert_eq!(state.metrics.is_some(), n == 4);
        assert_eq!(
            state.main.as_ref().unwrap().episode.status,
            nekos::drama::Status::Pending
        );
        assert_eq!(calls.lock().unwrap().len(), n);
    }
}

fn replay_prompts(v9: bool) -> PromptConfig {
    let mut p = drama_prompts();
    if v9 {
        p.drama_designer.as_mut().unwrap().intervention =
            Some(nekos::drama::InterventionConfig::default());
    }
    p
}

#[allow(clippy::similar_names)]
async fn drama_snapshot_replay(v9: bool) {
    drama_snapshot_replay_config(replay_prompts(v9), v9).await;
}

#[allow(clippy::similar_names)]
async fn drama_snapshot_replay_config(config: PromptConfig, v9: bool) {
    let (_dir, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "大家在卧室", "嘉祥")
        .await
        .unwrap();
    let planner = FakeActivityPlanner::default();
    let calls = planner.calls.clone();
    let writer = FakeWriter::new(vec![Err(Error::InvalidModelOutput("fail".into()))]);
    let writes = writer.writes.clone();
    let failing = Orchestrator::new(
        storage.clone(),
        writer,
        FakeCorrector::passing(0),
        config.clone(),
    )
    .with_activity_planner(Arc::new(planner.clone()));
    let initial = storage.activity_state(&session).await.unwrap();
    assert!(
        failing
            .run_turn(&session.id, "", Some("retry"))
            .await
            .is_err()
    );
    assert_eq!(storage.activity_state(&session).await.unwrap(), initial);
    let before = calls.lock().unwrap().len();
    assert_eq!(before, 1);
    let first_input = writes.lock().unwrap()[0].clone();
    let writer = FakeWriter::successful(2);
    let writes = writer.writes.clone();
    let runtime = Orchestrator::new(storage.clone(), writer, FakeCorrector::passing(2), config)
        .with_activity_planner(Arc::new(planner));
    runtime
        .run_turn(&session.id, "", Some("retry"))
        .await
        .unwrap();
    assert_eq!(calls.lock().unwrap().len(), before);
    assert_eq!(writes.lock().unwrap()[0], first_input);
    assert!(!format!("{first_input:?}").contains("selected_foreground"));
    let state = storage
        .activity_state(&storage.get_session(&session.id).await.unwrap())
        .await
        .unwrap();
    assert!(state.focus_history.is_empty());
    if v9 {
        assert!(state.drama_v2.as_ref().unwrap().main.is_some());
    } else {
        assert!(state.drama.as_ref().unwrap().current.is_some());
    }
    let second = runtime
        .run_turn(&session.id, "继续", Some("next"))
        .await
        .unwrap();
    assert_eq!(calls.lock().unwrap().len(), 2);
    let fork = storage
        .fork_before_with_activities(&session.id, &second.turn_id)
        .await
        .unwrap();
    assert_eq!(storage.activity_state(&fork).await.unwrap(), state);
}

#[tokio::test]
async fn activity_jump_audits_measure_from_settled_time_including_revisions() {
    for revise in [false, true] {
        let (_dir, storage) = database().await;
        let session = storage
            .create_session("2026-09-06T06:10:00+09:00", "大家在休息", "嘉祥")
            .await
            .unwrap();
        let writer = if revise {
            FakeWriter::new(vec![
                Ok(draft(999, "初稿。")),
                Ok(draft(999, "修订后的三分钟正文。")),
            ])
        } else {
            FakeWriter::new(vec![Ok(draft(999, "三分钟正文。"))])
        };
        let inputs = writer.writes.clone();
        let corrector = FakeCorrector::passing(1);
        {
            let mut audits = corrector.audits.lock().unwrap();
            audits.truncate(activity_prompts().corrector.audits.len());
            audits[0] = Ok(AuditResult {
                requires_revision: revise,
                review: "检查正文新增过程".into(),
                elapsed_minutes: Some(if revise { 7 } else { 3 }),
            });
            if revise {
                audits.push_back(Ok(AuditResult {
                    requires_revision: false,
                    review: "修订正文三分钟".into(),
                    elapsed_minutes: Some(3),
                }));
            }
        }
        if revise {
            corrector
                .verification
                .lock()
                .unwrap()
                .push_back(Ok(VerificationResult {
                    passed: true,
                    review: "通过".into(),
                }));
        }
        let runtime = Orchestrator::new(storage.clone(), writer, corrector, activity_prompts())
            .with_activity_planner(Arc::new(FakeActivityPlanner {
                jump_minutes: 120,
                ..Default::default()
            }));
        let turn = runtime
            .run_turn(&session.id, "两小时后", None)
            .await
            .unwrap();
        assert_eq!(turn.end_time, "2026-09-06T08:13:00+09:00");
        let session = storage.get_session(&session.id).await.unwrap();
        assert_eq!(
            storage
                .activity_state(&session)
                .await
                .unwrap()
                .through_time
                .as_deref(),
            Some("2026-09-06T08:10:00+09:00")
        );
        let inputs = inputs.lock().unwrap();
        assert_eq!(inputs.len(), if revise { 2 } else { 1 });
        assert!(
            inputs
                .iter()
                .all(|i| i.contains("narrative_start_time")
                    && i.contains("2026-09-06T08:10:00+09:00"))
        );
    }
}

#[tokio::test]
async fn activity_protocol_repair_is_bounded_logged_and_atomic() {
    for failures in [1, 3] {
        let (_dir, storage) = database().await;
        let session = storage
            .create_session("2026-09-03T12:00:00+09:00", "大家在睡觉", "嘉祥")
            .await
            .unwrap();
        let planner = FakeActivityPlanner::default();
        *planner.invalid_remaining.lock().unwrap() = failures;
        let calls = planner.calls.clone();
        let initial = storage.activity_state(&session).await.unwrap();
        let runtime = Orchestrator::new(
            storage.clone(),
            FakeWriter::successful(1),
            FakeCorrector::passing(1),
            activity_prompts(),
        )
        .with_activity_planner(Arc::new(planner));
        let result = runtime.run_turn(&session.id, "", Some("repair")).await;
        assert_eq!(result.is_ok(), failures == 1);
        let attempts = storage.attempts(&session.id).await.unwrap();
        let stages = storage.stages(&attempts[0].id).await.unwrap();
        assert_eq!(
            stages
                .iter()
                .filter(|s| s.stage == "activity_invalid")
                .count(),
            failures
        );
        assert_eq!(
            stages
                .iter()
                .filter(|s| s.stage == "activity_validation_error")
                .count(),
            failures
        );
        let requests = calls.lock().unwrap().clone();
        assert_eq!(requests.len(), if failures == 1 { 2 } else { 3 });
        let original: serde_json::Value = serde_json::from_str(&requests[0]).unwrap();
        let correction: serde_json::Value = serde_json::from_str(&requests[1]).unwrap();
        assert_eq!(original["state"], correction["state"]);
        assert_eq!(original["pending_draws"], correction["pending_draws"]);
        assert!(
            correction["protocol_correction"]["error"]
                .as_str()
                .unwrap()
                .contains("target time")
        );
        drop(requests);
        if failures == 3 {
            assert_eq!(storage.activity_state(&session).await.unwrap(), initial);
            // Exhausted bad outputs are not cached: a fresh retry can succeed.
            assert!(
                runtime
                    .run_turn(&session.id, "", Some("repair"))
                    .await
                    .is_ok()
            );
        }
    }
}

#[tokio::test]
async fn activities_commit_atomically_replay_after_writer_failure_and_fork() {
    let (_dir, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "大家在睡觉", "嘉祥")
        .await
        .unwrap();
    let planner = FakeActivityPlanner {
        focus: true,
        ..Default::default()
    };
    let calls = planner.calls.clone();
    let failing = Orchestrator::new(
        storage.clone(),
        FakeWriter::new(vec![Err(Error::InvalidModelOutput("fail".into()))]),
        FakeCorrector::passing(0),
        activity_prompts(),
    )
    .with_activity_planner(Arc::new(planner.clone()));
    let initial = storage.activity_state(&session).await.unwrap();
    assert!(
        failing
            .run_turn(&session.id, "", Some("retry"))
            .await
            .is_err()
    );
    assert_eq!(storage.activity_state(&session).await.unwrap(), initial);
    let calls_before = calls.lock().unwrap().len();
    assert_eq!(calls_before, 1);
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(2),
        FakeCorrector::passing(2),
        activity_prompts(),
    )
    .with_activity_planner(Arc::new(planner));
    let first = runtime
        .run_turn(&session.id, "", Some("retry"))
        .await
        .unwrap();
    assert_eq!(calls.lock().unwrap().len(), calls_before); // replayed full preparation, no model resampling
    let loaded = storage.get_session(&session.id).await.unwrap();
    let first_state = storage.activity_state(&loaded).await.unwrap();
    assert_eq!(first_state.activities.len(), 7);
    assert_eq!(first_state.focus_history.len(), 1);
    assert_eq!(first_state.focus_history[0].actor, "香草");
    assert_eq!(
        runtime
            .run_turn(&session.id, "", Some("retry"))
            .await
            .unwrap(),
        first
    );
    let second = runtime
        .run_turn(&session.id, "继续", Some("second"))
        .await
        .unwrap();
    let fork = storage
        .fork_before_with_activities(&session.id, &second.turn_id)
        .await
        .unwrap();
    assert_eq!(storage.activity_state(&fork).await.unwrap(), first_state);
}

#[tokio::test]
async fn sequence_observes_only_revised_final_and_preserves_brief_during_repair() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let writer = FakeWriter::new(vec![
        Ok(draft(1, "香草：未通过的初稿。")),
        Ok(draft(1, "香草：修复后的唯一终稿。")),
        Ok(draft(1, "巧克力：下一轮。")),
    ]);
    let captured_inputs = writer.writes.clone();
    let corrector = FakeCorrector::passing(2);
    corrector.audits.lock().unwrap()[0] = Ok(AuditResult {
        requires_revision: true,
        review: "修复事实".into(),
        elapsed_minutes: Some(1),
    });
    corrector
        .verification
        .lock()
        .unwrap()
        .push_back(Ok(VerificationResult {
            passed: true,
            review: "ok".into(),
        }));
    let director = FakeDirector::default();
    let inputs = director.inputs.clone();
    let runtime = Orchestrator::new(storage.clone(), writer, corrector, sequence_prompts())
        .with_director(Arc::new(director));
    runtime
        .run_turn(&session.id, "", Some("repair"))
        .await
        .unwrap();
    runtime
        .run_turn(&session.id, "", Some("after-repair"))
        .await
        .unwrap();
    assert!(captured_inputs.lock().unwrap()[1].contains("Sequence Director"));
    let inputs = inputs.lock().unwrap();
    assert!(inputs[1].contains("修复后的唯一终稿"));
    assert!(!inputs[1].contains("未通过的初稿"));
    assert_eq!(inputs.len(), 2);
}

#[tokio::test]
async fn concurrent_sequence_attempts_commit_only_one_snapshot() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let ready = Arc::new(Barrier::new(2));
    let first = Orchestrator::new(
        storage.clone(),
        FakeWriter::concurrent(ready.clone()),
        FakeCorrector::passing(1),
        sequence_prompts(),
    )
    .with_director(Arc::new(FakeDirector::default()));
    let second = Orchestrator::new(
        storage.clone(),
        FakeWriter::concurrent(ready),
        FakeCorrector::passing(1),
        sequence_prompts(),
    )
    .with_director(Arc::new(FakeDirector::default()));
    let (left, right) = tokio::join!(
        first.run_turn(&session.id, "left", Some("seq-left")),
        second.run_turn(&session.id, "right", Some("seq-right"))
    );
    assert_ne!(left.is_ok(), right.is_ok());
    let session = storage.get_session(&session.id).await.unwrap();
    assert_eq!(
        storage
            .sequence_state(&session)
            .await
            .unwrap()
            .active
            .unwrap()
            .revision,
        1
    );
    assert_eq!(storage.history(&session.id).await.unwrap().len(), 1);
}

#[tokio::test]
async fn concurrent_activity_attempts_commit_only_one_snapshot() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let barrier = Arc::new(Barrier::new(2));
    let first = Orchestrator::new(
        storage.clone(),
        FakeWriter::concurrent(barrier.clone()),
        FakeCorrector::passing(1),
        activity_prompts(),
    )
    .with_activity_planner(Arc::new(FakeActivityPlanner::default()));
    let second = Orchestrator::new(
        storage.clone(),
        FakeWriter::concurrent(barrier),
        FakeCorrector::passing(1),
        activity_prompts(),
    )
    .with_activity_planner(Arc::new(FakeActivityPlanner::default()));
    let (left, right) = tokio::join!(
        first.run_turn(&session.id, "left", Some("a")),
        second.run_turn(&session.id, "right", Some("b"))
    );
    assert_ne!(left.is_ok(), right.is_ok());
    assert_eq!(storage.history(&session.id).await.unwrap().len(), 1);
    let current = storage.get_session(&session.id).await.unwrap();
    assert_eq!(
        storage
            .activity_state(&current)
            .await
            .unwrap()
            .activities
            .len(),
        7
    );
}

#[tokio::test]
async fn activity_state_is_not_backfilled_for_preexisting_session() {
    let (dir, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let db = tokio_rusqlite::rusqlite::Connection::open(dir.path().join("world.sqlite3")).unwrap();
    db.execute_batch("DROP TABLE activity_initial_states; DROP TABLE activity_snapshots;")
        .unwrap();
    let reopened = Storage::open(dir.path().join("world.sqlite3"))
        .await
        .unwrap();
    assert!(matches!(
        reopened.activity_state(&session).await,
        Err(Error::IncompatibleActivityState)
    ));
    assert!(reopened.get_session(&session.id).await.is_ok());
}

#[tokio::test]
async fn pre_sequence_sessions_remain_incompatible_after_database_migration() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("old.sqlite");
    let storage = Storage::open(&path).await.unwrap();
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    // Model an existing database before the sequence tables were introduced.
    let db = tokio_rusqlite::rusqlite::Connection::open(&path).unwrap();
    db.execute_batch("DROP TABLE sequence_snapshots; DROP TABLE sequence_initial_states;")
        .unwrap();
    drop(db);
    let reopened = Storage::open(&path).await.unwrap();
    assert!(matches!(
        reopened.sequence_state(&session).await,
        Err(Error::IncompatibleSequenceState)
    ));
    assert_eq!(reopened.get_session(&session.id).await.unwrap(), session);
}

#[tokio::test]
async fn sequence_state_commits_with_lag_is_idempotent_and_forks_at_boundary() {
    let (directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "canon", "嘉祥")
        .await
        .unwrap();
    let director = FakeDirector::default();
    let inputs = director.inputs.clone();
    let writer = FakeWriter::successful(3);
    let captured_inputs = writer.writes.clone();
    let histories = writer.histories.clone();
    let runtime = Orchestrator::new(
        storage.clone(),
        writer,
        FakeCorrector::passing(3),
        sequence_prompts(),
    )
    .with_director(Arc::new(director));
    let first = runtime
        .run_turn(&session.id, "大家去游乐园", Some("s1"))
        .await
        .unwrap();
    let duplicate = runtime
        .run_turn(&session.id, "ignored", Some("s1"))
        .await
        .unwrap();
    assert_eq!(first.turn_id, duplicate.turn_id);
    assert_eq!(inputs.lock().unwrap().len(), 1);
    let second = runtime.run_turn(&session.id, "", Some("s2")).await.unwrap();
    let context = storage.load_context(&session.id).await.unwrap();
    let state = storage.sequence_state(&context.session).await.unwrap();
    assert_eq!(
        state.observed_through_turn_id.as_deref(),
        Some(first.turn_id.as_str())
    );
    assert_eq!(state.active.as_ref().unwrap().revision, 2);
    assert!(state.setups.is_empty()); // planned developments did not become setups
    assert!(captured_inputs.lock().unwrap()[0].contains("Sequence Director"));
    assert!(!format!("{:?}", histories.lock().unwrap()[1]).contains("Sequence Director"));
    let reopened = Storage::open(directory.path().join("world.sqlite3"))
        .await
        .unwrap();
    assert_eq!(
        reopened.sequence_state(&context.session).await.unwrap(),
        state
    );
    let fork = storage
        .fork_before_with_sequence(&session.id, &second.turn_id)
        .await
        .unwrap();
    let fork_state = storage.sequence_state(&fork).await.unwrap();
    assert_eq!(fork_state.active.unwrap().revision, 1);
    assert_eq!(fork_state.observed_through_turn_id, None);
    runtime
        .run_turn(&fork.id, "不看地图，聊点别的", Some("fork"))
        .await
        .unwrap();
    let calls = inputs.lock().unwrap();
    assert!(!calls[2].contains(&second.turn_id));
    assert!(calls[2].contains("不看地图"));
}

#[tokio::test]
async fn sequence_failures_do_not_advance_and_old_sessions_are_not_backfilled() {
    let (_dir, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let initial = storage.sequence_state(&session).await.unwrap();
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(0),
        FakeCorrector::passing(0),
        sequence_prompts(),
    )
    .with_director(Arc::new(FakeDirector {
        fail: true,
        ..FakeDirector::default()
    }));
    assert!(
        runtime
            .run_turn(&session.id, "", Some("fail"))
            .await
            .is_err()
    );
    assert_eq!(storage.sequence_state(&session).await.unwrap(), initial);
    let failed_writer =
        FakeWriter::new(vec![Err(Error::InvalidModelOutput("writer failed".into()))]);
    let runtime = Orchestrator::new(
        storage.clone(),
        failed_writer,
        FakeCorrector::passing(0),
        sequence_prompts(),
    )
    .with_director(Arc::new(FakeDirector::default()));
    assert!(
        runtime
            .run_turn(&session.id, "", Some("writer-fail"))
            .await
            .is_err()
    );
    assert_eq!(storage.sequence_state(&session).await.unwrap(), initial);
    // A legacy (director-disabled) turn has no sequence snapshot.
    let legacy = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(1),
        FakeCorrector::passing(1),
        prompts(),
    );
    legacy
        .run_turn(&session.id, "old", Some("legacy"))
        .await
        .unwrap();
    assert!(matches!(
        runtime.run_turn(&session.id, "", Some("no-backfill")).await,
        Err(Error::IncompatibleSequenceState)
    ));
    assert_eq!(storage.history(&session.id).await.unwrap().len(), 1);
}

#[tokio::test]
async fn v1_sequence_state_is_rejected_without_rewriting_data() {
    let (dir, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let db = tokio_rusqlite::rusqlite::Connection::open(dir.path().join("world.sqlite3")).unwrap();
    // The old shape must be rejected by version before deserializing the new beat schema.
    let old = r#"{"version":1,"active":{"developments":[]}}"#;
    db.execute(
        "UPDATE sequence_initial_states SET state_json=?1 WHERE session_id=?2",
        [old, &session.id],
    )
    .unwrap();
    assert!(matches!(
        storage.sequence_state(&session).await,
        Err(Error::IncompatibleSequenceState)
    ));
    let retained: String = db
        .query_row(
            "SELECT state_json FROM sequence_initial_states WHERE session_id=?1",
            [&session.id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(retained, old);
}

fn draft(elapsed_minutes: u32, narrative: &str) -> TurnDraft {
    TurnDraft {
        elapsed_minutes,
        narrative: narrative.into(),
        options: Vec::new(),
    }
}

fn output<T>(value: T) -> ModelOutput<T> {
    ModelOutput {
        value,
        metrics: ModelMetrics {
            duration_ms: 7,
            request_attempts: 1,
            retry_wait_ms: 0,
        },
        usage: Usage {
            input_tokens: 10,
            cached_input_tokens: 5,
            cache_write_input_tokens: 0,
            output_tokens: 5,
            visible_output_tokens: 4,
            reasoning_tokens: 1,
            total_tokens: 15,
        },
        response: None,
        continuation: None,
    }
}

fn future_time() -> String {
    (OffsetDateTime::now_utc() + Duration::hours(1))
        .format(&Rfc3339)
        .unwrap()
}

async fn database() -> (tempfile::TempDir, Storage) {
    let directory = tempfile::tempdir().unwrap();
    let storage = Storage::open(directory.path().join("world.sqlite3"))
        .await
        .unwrap();
    (directory, storage)
}

fn bakery_scene() -> SceneFile {
    SceneFile {
        version: 1,
        id: "bakery-noon".into(),
        title: "Bakery Noon".into(),
        character_canon: "巧克力很活泼。".into(),
        current_time: "2026-09-03T12:00:00+09:00".into(),
        context: "### 时间：2026-09-03T12:00:00+09:00\n\n世界：嘉祥回到店里。".into(),
    }
}

#[tokio::test]
async fn successful_turn_atomically_commits_and_reuses_explicit_cache() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "canon", "嘉祥")
        .await
        .unwrap();
    let writer = FakeWriter::successful(2);
    let creations = writer.cache_creations.clone();
    let histories = writer.histories.clone();
    let runtime = Orchestrator::new(
        storage.clone(),
        writer,
        FakeCorrector::passing(2),
        prompts(),
    );

    let first = runtime
        .run_turn(&session.id, "嘉祥：我回来了。", Some("request-1"))
        .await
        .unwrap();
    let second = runtime
        .run_turn(&session.id, "嘉祥：下午好。", Some("request-2"))
        .await
        .unwrap();
    let context = storage.load_context(&session.id).await.unwrap();

    assert_eq!(first.end_time, "2026-09-03T12:01:00+09:00");
    assert_eq!(second.end_time, "2026-09-03T12:02:00+09:00");
    assert_eq!(context.transcript.len(), 2);
    assert_eq!(*creations.lock().unwrap(), 1);
    let attempts = storage.attempts(&session.id).await.unwrap();
    assert_eq!(
        attempts.iter().filter(|a| a.status == "completed").count(),
        2
    );
    let stages = storage.stages(&attempts[0].id).await.unwrap();
    let writer_stage = stages
        .iter()
        .find(|stage| stage.stage == "writer_draft")
        .unwrap();
    assert_eq!(writer_stage.duration_ms, 7);
    assert_eq!(writer_stage.request_attempts, 1);
    assert_eq!(writer_stage.retry_wait_ms, 0);
    assert!(!writer_stage.output.contains("thoughtSignature"));
    let histories = histories.lock().unwrap();
    assert!(histories[0].is_empty());
    assert_eq!(histories[1].len(), 2);
    assert_eq!(histories[1][0].role, "user");
    assert_eq!(histories[1][1].role, "model");
    assert!(histories[1][1].parts[0].get("thoughtSignature").is_none());
}

#[tokio::test]
async fn inline_writer_skips_explicit_cache_and_replays_full_history() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "canon", "嘉祥")
        .await
        .unwrap();
    let writer = FakeWriter::successful(2).inline();
    let creations = writer.cache_creations.clone();
    let histories = writer.histories.clone();
    let runtime = Orchestrator::new(
        storage.clone(),
        writer,
        FakeCorrector::passing(2),
        prompts(),
    );

    runtime
        .run_turn(&session.id, "第一轮", Some("inline-1"))
        .await
        .unwrap();
    runtime
        .run_turn(&session.id, "第二轮", Some("inline-2"))
        .await
        .unwrap();

    assert_eq!(*creations.lock().unwrap(), 0);
    {
        let histories = histories.lock().unwrap();
        assert!(!histories[0].is_empty());
        assert_eq!(histories[1].len(), 2);
    }
    let attempts = storage.attempts(&session.id).await.unwrap();
    for attempt in attempts {
        let stages = storage.stages(&attempt.id).await.unwrap();
        assert!(
            stages
                .iter()
                .any(|stage| { stage.stage == "cache_inline" && stage.provider == "openrouter" })
        );
        assert!(
            stages
                .iter()
                .any(|stage| { stage.stage == "writer_draft" && stage.provider == "openrouter" })
        );
    }
}

#[tokio::test]
async fn committed_signature_is_stripped_from_storage_and_later_history() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "canon", "嘉祥")
        .await
        .unwrap();
    let writer = FakeWriter::successful(2);
    let histories = writer.histories.clone();
    let runtime = Orchestrator::new(
        storage.clone(),
        writer,
        FakeCorrector::passing(2),
        prompts(),
    );

    let first = runtime
        .run_turn(&session.id, "第一轮", Some("signature-off-1"))
        .await
        .unwrap();
    runtime
        .run_turn(&session.id, "第二轮", Some("signature-off-2"))
        .await
        .unwrap();

    let stored = storage
        .writer_response(&first.turn_id, "fake-writer")
        .await
        .unwrap()
        .unwrap();
    assert!(stored.parts[0].get("thoughtSignature").is_none());
    let histories = histories.lock().unwrap();
    assert_eq!(histories[1].len(), 2);
    assert!(histories[1][1].parts[0].get("thoughtSignature").is_none());
}

#[tokio::test]
async fn passing_continuity_audit_overrides_writer_elapsed_time() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::new(vec![Ok(draft(99, "香草：很快就好。"))]),
        FakeCorrector::passing(1),
        prompts(),
    );

    let turn = runtime.run_turn(&session.id, "hello", None).await.unwrap();

    assert_eq!(turn.end_time, "2026-09-03T12:01:00+09:00");
}

#[tokio::test]
async fn cache_creation_failure_falls_back_to_inline_writer_context() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "canon", "嘉祥")
        .await
        .unwrap();
    let writer = FakeWriter::successful(2).with_cache_failure("cache API unavailable");
    let captured_inputs = writer.writes.clone();
    let histories = writer.histories.clone();
    let runtime = Orchestrator::new(
        storage.clone(),
        writer,
        FakeCorrector::passing(2),
        prompts(),
    );

    let turn = runtime
        .run_turn(&session.id, "嘉祥：继续。", Some("cache-fallback"))
        .await
        .unwrap();
    runtime
        .run_turn(&session.id, "嘉祥：再继续。", Some("cache-fallback-2"))
        .await
        .unwrap();

    assert_eq!(turn.narrative, "巧克力：主人，欢迎回来！");
    {
        let inputs = captured_inputs.lock().unwrap();
        assert!(inputs[0].contains("## 本轮用户输入"));
        assert!(!inputs[0].contains("## 已提交对话记录"));
    }
    let attempt = storage.attempts(&session.id).await.unwrap().remove(0);
    let stages = storage.stages(&attempt.id).await.unwrap();
    assert!(stages.iter().any(|stage| stage.stage == "cache_fallback"));
    let histories = histories.lock().unwrap();
    assert!(
        histories[0][0].parts[0]["text"]
            .as_str()
            .unwrap()
            .contains("## 主控人物")
    );
    assert!(
        !histories[1][0].parts[0]["text"]
            .as_str()
            .unwrap()
            .contains("已提交对话记录\n\n（无）")
    );
    assert_eq!(histories[1].len(), 2);
    assert!(histories[1][1].parts[0].get("thoughtSignature").is_none());
}

#[tokio::test]
async fn request_id_is_idempotent_and_committed_once() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(1),
        FakeCorrector::passing(1),
        prompts(),
    );
    let first = runtime
        .run_turn(&session.id, "hello", Some("same-request"))
        .await
        .unwrap();
    let second = runtime
        .run_turn(&session.id, "ignored", Some("same-request"))
        .await
        .unwrap();
    assert_eq!(first, second);
    assert_eq!(storage.history(&session.id).await.unwrap().len(), 1);
}

#[tokio::test]
async fn request_id_is_scoped_to_session() {
    let (_directory, storage) = database().await;
    let first_session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let second_session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(2),
        FakeCorrector::passing(2),
        prompts(),
    );

    let first = runtime
        .run_turn(&first_session.id, "first", Some("shared-request"))
        .await
        .unwrap();
    let second = runtime
        .run_turn(&second_session.id, "second", Some("shared-request"))
        .await
        .unwrap();

    assert_ne!(first.turn_id, second.turn_id);
    assert_eq!(storage.history(&first_session.id).await.unwrap().len(), 1);
    assert_eq!(storage.history(&second_session.id).await.unwrap().len(), 1);
}

#[tokio::test]
async fn legacy_global_request_id_constraint_is_migrated() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("world.sqlite3");
    {
        let database = tokio_rusqlite::rusqlite::Connection::open(&path).unwrap();
        database
            .execute_batch(
                "CREATE TABLE turns (
                    id TEXT PRIMARY KEY,
                    session_id TEXT NOT NULL REFERENCES sessions(id),
                    parent_turn_id TEXT REFERENCES turns(id),
                    request_id TEXT NOT NULL UNIQUE,
                    turn_sequence INTEGER NOT NULL CHECK (turn_sequence > 0),
                    user_input TEXT NOT NULL,
                    end_time TEXT NOT NULL,
                    usage_json TEXT NOT NULL,
                    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
                    UNIQUE(session_id, turn_sequence)
                );",
            )
            .unwrap();
    }
    let storage = Storage::open(&path).await.unwrap();
    let first_session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let second_session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(2),
        FakeCorrector::passing(2),
        prompts(),
    );
    runtime
        .run_turn(&first_session.id, "first", Some("shared-request"))
        .await
        .unwrap();
    runtime
        .run_turn(&second_session.id, "second", Some("shared-request"))
        .await
        .unwrap();
    assert_eq!(storage.history(&first_session.id).await.unwrap().len(), 1);
    assert_eq!(storage.history(&second_session.id).await.unwrap().len(), 1);
}

#[tokio::test]
async fn every_configured_audit_is_executed_and_recorded() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(1),
        FakeCorrector {
            audits: Arc::new(Mutex::new(VecDeque::from_iter((0..5).map(|_| {
                Ok(AuditResult {
                    requires_revision: false,
                    review: "通过。".into(),
                    elapsed_minutes: Some(1),
                })
            })))),
            verification: Arc::new(Mutex::new(VecDeque::new())),
        },
        prompts_with_audit_count(5),
    );

    runtime.run_turn(&session.id, "hello", None).await.unwrap();

    let attempt = storage.attempts(&session.id).await.unwrap().remove(0);
    let stages = storage.stages(&attempt.id).await.unwrap();
    let audit_stages = stages
        .iter()
        .filter(|stage| stage.stage.starts_with("audit_"))
        .map(|stage| stage.stage.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        audit_stages,
        [
            "audit_audit_0",
            "audit_audit_1",
            "audit_audit_2",
            "audit_audit_3",
            "audit_audit_4",
        ]
    );
}

#[tokio::test]
async fn required_stage_failure_commits_no_gameplay_but_keeps_attempt_diagnostics() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let corrector = FakeCorrector {
        audits: Arc::new(Mutex::new(VecDeque::from([
            Err(Error::InvalidModelOutput("audit failed".into())),
            Ok(AuditResult {
                requires_revision: false,
                review: "通过。".into(),
                elapsed_minutes: Some(1),
            }),
            Ok(AuditResult {
                requires_revision: false,
                review: "通过。".into(),
                elapsed_minutes: Some(1),
            }),
            Ok(AuditResult {
                requires_revision: false,
                review: "通过。".into(),
                elapsed_minutes: Some(1),
            }),
        ]))),
        verification: Arc::new(Mutex::new(VecDeque::new())),
    };
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(1),
        corrector,
        prompts(),
    );
    assert!(runtime.run_turn(&session.id, "hello", None).await.is_err());
    assert!(storage.history(&session.id).await.unwrap().is_empty());
    let attempts = storage.attempts(&session.id).await.unwrap();
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].status, "failed");
    assert!(!storage.stages(&attempts[0].id).await.unwrap().is_empty());
}

#[tokio::test]
async fn parallel_audit_failure_keeps_successful_sibling_diagnostics() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let pass = || {
        Ok(AuditResult {
            requires_revision: false,
            review: "通过。".into(),
            elapsed_minutes: Some(1),
        })
    };
    let corrector = FakeCorrector {
        audits: Arc::new(Mutex::new(VecDeque::from([
            pass(),
            Err(Error::InvalidModelOutput("parallel audit failed".into())),
            pass(),
            pass(),
        ]))),
        verification: Arc::new(Mutex::new(VecDeque::new())),
    };
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(1),
        corrector,
        prompts(),
    );
    assert!(runtime.run_turn(&session.id, "hello", None).await.is_err());
    let attempt = storage.attempts(&session.id).await.unwrap().remove(0);
    assert_eq!(attempt.status, "failed");
    let stages = storage.stages(&attempt.id).await.unwrap();
    assert_eq!(stages.len(), 6);
    assert_eq!(
        stages
            .iter()
            .filter(|s| s.stage.ends_with("_error"))
            .count(),
        1
    );
    assert!(storage.history(&session.id).await.unwrap().is_empty());
}

#[tokio::test]
async fn audit_diagnostics_are_saved_before_a_slow_sibling_finishes() {
    struct Gated {
        calls: std::sync::atomic::AtomicUsize,
        release: Arc<tokio::sync::Notify>,
    }
    impl CorrectorClient for Gated {
        fn model_name(&self) -> &'static str {
            "gated"
        }
        async fn audit(
            &self,
            _: &str,
            _: &str,
            _: &str,
            _: &str,
            _: &str,
        ) -> Result<ModelOutput<AuditResult>> {
            if self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                self.release.notified().await;
                return Err(Error::RequestTimeout("slow audit".into()));
            }
            Ok(output(AuditResult {
                requires_revision: false,
                review: "pass".into(),
                elapsed_minutes: Some(1),
            }))
        }
        fn verify(
            &self,
            _: &str,
            _: &str,
            _: &str,
            _: &str,
            _: &str,
        ) -> impl Future<Output = Result<ModelOutput<VerificationResult>>> + Send {
            std::future::ready(Err(Error::InvalidModelOutput(
                "unexpected verification".into(),
            )))
        }
    }
    let (_dir, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let release = Arc::new(tokio::sync::Notify::new());
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(1),
        Gated {
            calls: std::sync::atomic::AtomicUsize::new(0),
            release: release.clone(),
        },
        prompts(),
    );
    let id = session.id.clone();
    let task = tokio::spawn(async move { runtime.run_turn(&id, "hello", None).await });
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            if let Some(attempt) = storage.attempts(&session.id).await.unwrap().first() {
                let stages = storage.stages(&attempt.id).await.unwrap();
                if stages
                    .iter()
                    .filter(|s| s.stage.starts_with("audit_"))
                    .count()
                    == 3
                {
                    break;
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    assert!(!task.is_finished());
    release.notify_one();
    assert!(matches!(task.await.unwrap(), Err(Error::RequestTimeout(_))));
    assert!(storage.history(&session.id).await.unwrap().is_empty());
}

#[tokio::test]
async fn revision_is_written_once_and_verified_before_commit() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let writer = FakeWriter::new(vec![
        Ok(draft(1, "香草：初稿。")),
        Ok(draft(2, "香草：修订稿。")),
    ]);
    let write_inputs = writer.writes.clone();
    let histories = writer.histories.clone();
    let mut audits = VecDeque::new();
    audits.push_back(Ok(AuditResult {
        requires_revision: true,
        review: "需要修复。".into(),
        elapsed_minutes: Some(4),
    }));
    for _ in 0..3 {
        audits.push_back(Ok(AuditResult {
            requires_revision: false,
            review: "通过。".into(),
            elapsed_minutes: Some(1),
        }));
    }
    audits.push_back(Ok(AuditResult {
        requires_revision: false,
        review: "通过。".into(),
        elapsed_minutes: Some(7),
    }));
    let corrector = FakeCorrector {
        audits: Arc::new(Mutex::new(audits)),
        verification: Arc::new(Mutex::new(VecDeque::from([Ok(VerificationResult {
            passed: true,
            review: "通过。".into(),
        })]))),
    };
    let runtime = Orchestrator::new(storage.clone(), writer, corrector, prompts());
    let turn = runtime.run_turn(&session.id, "hello", None).await.unwrap();
    assert_eq!(turn.narrative, "香草：修订稿。");
    assert_eq!(turn.end_time, "2026-09-03T12:07:00+09:00");
    {
        let write_inputs = write_inputs.lock().unwrap();
        assert_eq!(write_inputs.len(), 2);
        assert!(write_inputs[1].contains("## [audit_0]"));
        assert!(write_inputs[1].contains("需要修复。"));
        assert!(!write_inputs[1].contains("## [audit_1]"));
    }
    {
        let histories = histories.lock().unwrap();
        assert!(histories[0].is_empty());
        assert_eq!(histories[1].len(), 2);
        assert_eq!(
            histories[1][1].parts[0]["thoughtSignature"],
            "signature:香草：初稿。"
        );
    }
    let stored = storage
        .writer_response(&turn.turn_id, "fake-writer")
        .await
        .unwrap()
        .unwrap();
    assert!(stored.parts[0].get("thoughtSignature").is_none());
}

#[tokio::test]
async fn failed_verification_gets_another_targeted_revision() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let writer = FakeWriter::new(vec![
        Ok(draft(1, "香草：初稿。")),
        Ok(draft(2, "香草：仍有残留。")),
        Ok(draft(3, "香草：最终修订稿。")),
    ]);
    let write_inputs = writer.writes.clone();
    let histories = writer.histories.clone();
    let mut audits = VecDeque::new();
    audits.push_back(Ok(AuditResult {
        requires_revision: true,
        review: "删除职责表达。".into(),
        elapsed_minutes: Some(4),
    }));
    for _ in 0..3 {
        audits.push_back(Ok(AuditResult {
            requires_revision: false,
            review: "通过。".into(),
            elapsed_minutes: Some(1),
        }));
    }
    audits.push_back(Ok(AuditResult {
        requires_revision: false,
        review: "通过。".into(),
        elapsed_minutes: Some(9),
    }));
    let corrector = FakeCorrector {
        audits: Arc::new(Mutex::new(audits)),
        verification: Arc::new(Mutex::new(VecDeque::from([
            Ok(VerificationResult {
                passed: false,
                review: "仍有一句职责残留。".into(),
            }),
            Ok(VerificationResult {
                passed: true,
                review: "通过。".into(),
            }),
        ]))),
    };
    let runtime = Orchestrator::new(storage.clone(), writer, corrector, prompts());

    let turn = runtime.run_turn(&session.id, "hello", None).await.unwrap();

    assert_eq!(turn.narrative, "香草：最终修订稿。");
    assert_eq!(turn.end_time, "2026-09-03T12:09:00+09:00");
    {
        let write_inputs = write_inputs.lock().unwrap();
        assert_eq!(write_inputs.len(), 3);
        assert!(write_inputs[2].contains("## 最新终验残留"));
        assert!(write_inputs[2].contains("仍有一句职责残留。"));
        assert!(write_inputs[2].contains("删除职责表达。"));
    }
    let attempt = storage.attempts(&session.id).await.unwrap().remove(0);
    let stages = storage.stages(&attempt.id).await.unwrap();
    assert!(
        stages
            .iter()
            .any(|stage| stage.stage == "writer_revision_2")
    );
    assert!(stages.iter().any(|stage| stage.stage == "verification_2"));
    assert!(
        stages
            .iter()
            .any(|stage| stage.stage == "revision_continuity_2")
    );
    let histories = histories.lock().unwrap();
    assert_eq!(histories[1].len(), 2);
    assert_eq!(histories[2].len(), 4);
    assert_eq!(
        histories[2][1].parts[0]["thoughtSignature"],
        "signature:香草：初稿。"
    );
    assert_eq!(
        histories[2][3].parts[0]["thoughtSignature"],
        "signature:香草：仍有残留。"
    );
}

#[tokio::test]
async fn concurrent_turns_from_same_parent_cannot_both_commit() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let ready = Arc::new(Barrier::new(2));
    let first = Orchestrator::new(
        storage.clone(),
        FakeWriter::concurrent(ready.clone()),
        FakeCorrector::passing(1),
        prompts(),
    );
    let second = Orchestrator::new(
        storage.clone(),
        FakeWriter::concurrent(ready),
        FakeCorrector::passing(1),
        prompts(),
    );
    let (left, right) = tokio::join!(
        first.run_turn(&session.id, "left", Some("concurrent-left")),
        second.run_turn(&session.id, "right", Some("concurrent-right"))
    );
    assert_ne!(left.is_ok(), right.is_ok());
    let error = left.err().or_else(|| right.err()).unwrap();
    assert!(matches!(error, Error::ConcurrentTurnConflict));
    assert_eq!(storage.history(&session.id).await.unwrap().len(), 1);
}

#[tokio::test]
async fn concurrent_retries_share_result_and_close_both_attempts() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let ready = Arc::new(Barrier::new(2));
    let first = Orchestrator::new(
        storage.clone(),
        FakeWriter::concurrent(ready.clone()),
        FakeCorrector::passing(1),
        prompts(),
    );
    let second = Orchestrator::new(
        storage.clone(),
        FakeWriter::concurrent(ready),
        FakeCorrector::passing(1),
        prompts(),
    );

    let (left, right) = tokio::join!(
        first.run_turn(&session.id, "same", Some("concurrent-retry")),
        second.run_turn(&session.id, "same", Some("concurrent-retry"))
    );
    let left = left.unwrap();
    let right = right.unwrap();

    assert_eq!(left, right);
    assert_eq!(storage.history(&session.id).await.unwrap().len(), 1);
    let attempts = storage.attempts(&session.id).await.unwrap();
    assert_eq!(attempts.len(), 2);
    assert!(attempts.iter().all(|attempt| attempt.status != "running"));
    assert_eq!(
        attempts
            .iter()
            .filter(|attempt| attempt.status == "duplicate")
            .count(),
        1
    );
}

#[tokio::test]
async fn fork_excludes_target_turn_and_inherits_boundary() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "canon", "嘉祥")
        .await
        .unwrap();
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(2),
        FakeCorrector::passing(2),
        prompts(),
    );
    let first = runtime
        .run_turn(&session.id, "first", Some("fork-first"))
        .await
        .unwrap();
    let second = runtime
        .run_turn(&session.id, "second", Some("fork-second"))
        .await
        .unwrap();
    let fork = storage
        .fork_before(&session.id, &second.turn_id)
        .await
        .unwrap();
    let context = storage.load_context(&fork.id).await.unwrap();
    assert_eq!(fork.player_character, "嘉祥");
    assert_eq!(fork.last_turn_id.as_deref(), Some(first.turn_id.as_str()));
    assert_eq!(context.transcript.len(), 1);
    assert_eq!(context.current_time, first.end_time);
    assert_eq!(context.character_canon, "canon");
}

#[tokio::test]
async fn fork_reuses_compatible_writer_cache_from_root_family() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "canon", "嘉祥")
        .await
        .unwrap();
    let writer = FakeWriter::new(vec![
        Ok(draft(1, "香草：第一轮。")),
        Ok(draft(1, "香草：第二轮。")),
        Ok(draft(1, "香草：分支轮。")),
    ]);
    let histories = writer.histories.clone();
    let runtime = Orchestrator::new(
        storage.clone(),
        writer.clone(),
        FakeCorrector::passing(3),
        prompts(),
    );
    let first = runtime
        .run_turn(&session.id, "first", Some("cache-root-first"))
        .await
        .unwrap();
    let second = runtime
        .run_turn(&session.id, "second", Some("cache-root-second"))
        .await
        .unwrap();
    let fork = storage
        .fork_before(&session.id, &second.turn_id)
        .await
        .unwrap();

    assert_eq!(storage.root_session_id(&fork.id).await.unwrap(), session.id);
    runtime
        .run_turn(&fork.id, "forked", Some("cache-fork-turn"))
        .await
        .unwrap();
    assert_eq!(*writer.cache_creations.lock().unwrap(), 1);
    assert_eq!(
        storage.load_context(&fork.id).await.unwrap().transcript[0]
            .turn
            .id,
        first.turn_id
    );
    let histories = histories.lock().unwrap();
    assert_eq!(histories[2].len(), 2);
    assert!(histories[2][1].parts[0].get("thoughtSignature").is_none());
}

#[tokio::test]
async fn history_search_is_confined_to_turn_chain() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(1),
        FakeCorrector::passing(1),
        prompts(),
    );
    let turn = runtime
        .run_turn(&session.id, "嘉祥拿起钥匙。", None)
        .await
        .unwrap();
    assert_eq!(
        storage
            .search_history(&session.id, "钥匙")
            .await
            .unwrap()
            .len(),
        1
    );
    let fork = storage
        .fork_before(&session.id, &turn.turn_id)
        .await
        .unwrap();
    assert!(
        storage
            .search_history(&fork.id, "钥匙")
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn scene_supplies_context_canon_and_time_without_synthetic_turn() {
    let (_directory, storage) = database().await;
    storage.import_scene(bakery_scene()).await.unwrap();
    assert!(storage.import_scene(bakery_scene()).await.is_err());
    let session = storage
        .create_session_from_scene("bakery-noon", "嘉祥")
        .await
        .unwrap();
    let context = storage.load_context(&session.id).await.unwrap();
    assert_eq!(context.current_time, "2026-09-03T12:00:00+09:00");
    assert!(context.scene_context.contains("嘉祥回到店里"));
    assert_eq!(context.character_canon, "巧克力很活泼。");
    assert!(context.transcript.is_empty());
}

#[tokio::test]
async fn empty_input_runs_the_normal_writer_corrector_pipeline() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let writer = FakeWriter::successful(1);
    let inputs = writer.writes.clone();
    let runtime = Orchestrator::new(
        storage.clone(),
        writer,
        FakeCorrector::passing(1),
        prompts(),
    );
    runtime
        .run_turn(&session.id, "", Some("continue-turn"))
        .await
        .unwrap();
    assert_eq!(
        storage.history(&session.id).await.unwrap()[0].user_input,
        ""
    );
    assert!(inputs.lock().unwrap()[0].contains("## 本轮用户输入"));
}

#[tokio::test]
async fn new_database_omits_removed_director_tables() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("new.sqlite3");
    let _storage = Storage::open(&path).await.unwrap();
    let db = tokio_rusqlite::rusqlite::Connection::open(&path).unwrap();
    let found: i64 = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name IN ('director_decisions', 'turn_facet_observations', 'turn_intent_events', 'turn_action_candidates'))",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(found, 0);
}

#[tokio::test]
async fn legacy_director_database_is_rejected_without_modification() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("legacy.sqlite3");
    {
        let db = tokio_rusqlite::rusqlite::Connection::open(&path).unwrap();
        db.execute("CREATE TABLE director_decisions (id TEXT PRIMARY KEY)", [])
            .unwrap();
    }
    let before = std::fs::read(&path).unwrap();
    let Err(error) = Storage::open(&path).await else {
        panic!("legacy database unexpectedly opened");
    };
    assert!(matches!(error, Error::IncompatibleDatabaseSchema(_)));
    assert!(error.to_string().contains("use --database with a new path"));
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[tokio::test]
async fn session_requires_and_persists_player_character() {
    let (_directory, storage) = database().await;
    assert!(
        storage
            .create_session("2026-09-03T12:00:00+09:00", "", "")
            .await
            .is_err()
    );
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    assert_eq!(
        storage
            .get_session(&session.id)
            .await
            .unwrap()
            .player_character,
        "嘉祥"
    );
}
