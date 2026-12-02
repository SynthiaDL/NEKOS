use super::support::{
    EndpointClient, FakeReviewClient, FakeWriter, background_prompts, database, draft, output,
};
use crate::common::{PlanningFixture, StartupFixture, fixture_runtime};
use nekos::components::planning::{PlanningTask, persistence::planning_state, relationship::Group};
use nekos::components::sessions::{create_session, fork_before_validating_planning};
use nekos_inference::types::{ModelOutput, StructuredClient, StructuredRequest};
use serde_json::{Value, json};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use tokio::sync::Barrier;

const GROUP: &str = "vanilla_chocola_fond";
const CANDIDATE: &str = "vanilla_chocola:fond_amusement";
const BLOCKED_INPUT: &str = "本轮不要额外安排关系角色化，自然承接已有互动";

#[derive(Clone)]
struct RelationshipClient {
    offer: Arc<AtomicBool>,
    calls: Arc<Mutex<Vec<Value>>>,
}
impl Default for RelationshipClient {
    fn default() -> Self {
        Self {
            offer: Arc::new(AtomicBool::new(true)),
            calls: Arc::new(Mutex::new(Vec::new())),
        }
    }
}
impl StructuredClient for RelationshipClient {
    fn cache_identity(&self) -> Option<String> {
        Some("relationship-workflow-fixture-v1".into())
    }
    fn model_name(&self) -> &'static str {
        "relationship-workflow-fixture"
    }
    fn backend_name(&self) -> &'static str {
        "fixture"
    }
    fn complete(
        &self,
        request: StructuredRequest,
    ) -> nekos_inference::BackendFuture<'_, ModelOutput<Value>> {
        Box::pin(async move {
            let input: Value = serde_json::from_str(&request.input.text())?;
            if request.name == PlanningTask::InputConstraints.label() {
                return Ok(output(
                    json!({"required_actors":[], "rejected_hook_ids":[], "events_block_new_reason":null,
                    "relationships_block_new_reason": (input["current_input"] == BLOCKED_INPUT).then_some("本轮明确禁止额外关系角色化")}),
                ));
            }
            assert_eq!(request.name, PlanningTask::Relationships.label());
            assert!(input.get("current_input").is_none());
            self.calls.lock().unwrap().push(input.clone());
            let evidence = input["drama"]["opportunity_turns"]
                .as_array()
                .and_then(|turns| turns.last());
            let opportunities = if self.offer.load(Ordering::SeqCst)
                && let Some(evidence) = evidence
            {
                vec![json!({
                    "group_id": GROUP,
                    "candidates": [CANDIDATE],
                    "evidence": [{"turn": evidence}],
                })]
            } else {
                vec![]
            };
            assert!(input.get("committed_turns").is_none());
            let history = &request
                .logical_context
                .as_ref()
                .expect("relationships request binds logical context")
                .history;
            let realizations: Vec<_> = input["drama"]["realization_turns"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|turn| {
                    let turn_num = turn.as_u64().unwrap();
                    let header = format!("### Turn {turn_num} | ");
                    let entry_text = history
                        .iter()
                        .filter_map(|e| e.messages.first()?.parts.first()?["text"].as_str())
                        .find(|text| text.contains(&header))
                        .unwrap_or_else(|| panic!("missing history entry for turn {turn_num}"));
                    let narrative = entry_text
                        .split_once("\n\n场景：\n")
                        .expect("history entry must include narrative section")
                        .1;
                    let realized = narrative.contains("最喜欢巧克力");
                    json!({"turn": turn, "groups": if realized { vec![GROUP] } else { vec![] }})
                })
                .collect();
            Ok(output(json!({
                "opportunities": opportunities,
                "realizations": realizations,
            })))
        })
    }
}

fn relationship_prompts(
    runtime_fixture: &crate::common::RuntimeFixture,
    base_probability: f64,
    step: f64,
) -> StartupFixture {
    let mut config = background_prompts(runtime_fixture);
    let relationship = &mut config.planner.as_mut().unwrap().relationships;
    relationship.enabled = true;
    relationship.base_probability = base_probability;
    relationship.missed_probability_step = step;
    relationship.candidates.retain(|c| c.id == CANDIDATE);
    relationship.groups = vec![Group {
        id: GROUP.into(),
        actor: "香草".into(),
        counterpart: "巧克力".into(),
        definition: "香草明确表达对巧克力本人的喜爱与亲近。".into(),
        candidate_ids: vec![CANDIDATE.into()],
    }];
    assert!(config.drama_designer.is_none());
    config
}

async fn seed(storage: &nekos_storage::Storage) -> nekos_contracts::persistence::Session {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let session = create_session(storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::new(vec![Ok(draft(
            "巧克力：这页是草莓蛋糕！\n香草：旁边还有冰淇淋蛋糕。",
        ))]),
        FakeReviewClient::passing(1),
        background_prompts(&runtime_fixture),
    )
    .unwrap()
    .with_fixture_background(Arc::new(EndpointClient::default()));
    runtime
        .run_turn(&session.id, "一起翻蛋糕图鉴", "relationship-seed")
        .await
        .unwrap();
    storage.get_session(&session.id).await.unwrap()
}

fn writer_world(input: &str) -> Value {
    input
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|value| value.get("foreground").is_some())
        .expect("Writer must receive the Planning world projection")
}

#[tokio::test]
async fn independent_selection_replays_after_failure_and_never_becomes_a_direction() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_dir, storage) = database().await;
    let session = seed(&storage).await;
    let before = planning_state(&storage, &session.boundary()).await.unwrap();
    let client = RelationshipClient::default();
    let config = relationship_prompts(&runtime_fixture, 1.0, 0.05);
    let failing = fixture_runtime(
        storage.clone(),
        FakeWriter::new(vec![Err(
            nekos::components::error::Error::InvalidModelOutput("writer failed".into()).into(),
        )]),
        FakeReviewClient::passing(1),
        config.clone(),
    )
    .unwrap()
    .with_fixture_background(Arc::new(EndpointClient::default()))
    .fixture_client(
        [PlanningTask::Relationships, PlanningTask::InputConstraints],
        Arc::new(client.clone()),
    );
    assert!(
        failing
            .run_turn(&session.id, "继续看图鉴", "relationship-fail")
            .await
            .is_err()
    );
    assert_eq!(
        planning_state(&storage, &session.boundary()).await.unwrap(),
        before
    );
    assert_eq!(client.calls.lock().unwrap().len(), 1);

    let writer = FakeWriter::new(vec![
        Ok(draft("巧克力：这个蛋糕上有草莓。")),
        Ok(draft("香草：我翻到下一页。")),
    ]);
    let runtime = fixture_runtime(
        storage.clone(),
        writer.clone(),
        FakeReviewClient::passing(2),
        config,
    )
    .unwrap()
    .with_fixture_background(Arc::new(EndpointClient::default()))
    .fixture_client(
        [PlanningTask::Relationships, PlanningTask::InputConstraints],
        Arc::new(client.clone()),
    );
    runtime
        .run_turn(&session.id, "继续看图鉴", "relationship-retry")
        .await
        .unwrap();
    assert_eq!(client.calls.lock().unwrap().len(), 1);
    let current = storage.get_session(&session.id).await.unwrap();
    let selected = planning_state(&storage, &current.boundary()).await.unwrap();
    assert_eq!(selected.relationships.groups[GROUP].missed_opportunities, 1);
    assert_eq!(selected.relationships.choice.as_ref().unwrap().turn, 2);
    assert!(
        selected
            .drama
            .as_ref()
            .is_none_or(|drama| drama.directions.is_empty())
    );
    let written = writer_world(&writer.writes.lock().unwrap()[0]);
    assert_eq!(written["relationship_characterization"]["actor"], "香草");
    assert_eq!(
        written["relationship_characterization"]["counterpart"],
        "巧克力"
    );
    let attempts = storage.attempts(&session.id).await.unwrap();
    let retry = attempts
        .iter()
        .find(|attempt| attempt.request_id == "relationship-retry")
        .unwrap();
    let stages = storage.stages(&retry.id).await.unwrap();
    let diagnostic = stages
        .iter()
        .find(|stage| stage.stage == "relationship_draw")
        .unwrap();
    assert_eq!(diagnostic.backend, "local");
    assert_eq!(diagnostic.model, "relationship_opportunity_rng");
    let diagnostic: Value = serde_json::from_str(&diagnostic.output).unwrap();
    assert_eq!(diagnostic["chosen_candidate"], CANDIDATE);

    client.offer.store(false, Ordering::SeqCst);
    let quiet = runtime
        .run_turn(&session.id, "停下来看看窗外", "relationship-quiet")
        .await
        .unwrap();
    let current = storage.get_session(&session.id).await.unwrap();
    let next = planning_state(&storage, &current.boundary()).await.unwrap();
    assert_eq!(next.relationships.groups[GROUP].missed_opportunities, 1);
    assert!(next.relationships.choice.is_none());
    assert!(
        writer_world(&writer.writes.lock().unwrap()[1])
            .get("relationship_characterization")
            .is_none()
    );
    let fork = fork_before_validating_planning(&storage, &session.id, &quiet.turn_id)
        .await
        .unwrap();
    assert_eq!(
        planning_state(&storage, &fork.boundary()).await.unwrap(),
        selected
    );
}

#[tokio::test]
async fn natural_prose_realization_resets_accumulation_without_a_selected_characterization() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_dir, storage) = database().await;
    let session = seed(&storage).await;
    let client = RelationshipClient::default();
    let writer = FakeWriter::new(vec![
        Ok(draft("香草：我最喜欢巧克力这样开心的样子。")),
        Ok(draft("巧克力：下一页是水果塔。")),
    ]);
    let runtime = fixture_runtime(
        storage.clone(),
        writer.clone(),
        FakeReviewClient::passing(2),
        relationship_prompts(&runtime_fixture, 0.0, 0.0),
    )
    .unwrap()
    .with_fixture_background(Arc::new(EndpointClient::default()))
    .fixture_client(
        [PlanningTask::Relationships, PlanningTask::InputConstraints],
        Arc::new(client.clone()),
    );
    runtime
        .run_turn(&session.id, "继续看图鉴", "relationship-natural")
        .await
        .unwrap();
    let current = storage.get_session(&session.id).await.unwrap();
    let missed = planning_state(&storage, &current.boundary()).await.unwrap();
    assert_eq!(missed.relationships.groups[GROUP].missed_opportunities, 1);
    assert!(missed.relationships.choice.is_none());
    client.offer.store(false, Ordering::SeqCst);
    runtime
        .run_turn(&session.id, "继续", "relationship-observed")
        .await
        .unwrap();
    let current = storage.get_session(&session.id).await.unwrap();
    let observed = planning_state(&storage, &current.boundary()).await.unwrap();
    assert_eq!(observed.relationships.groups[GROUP].missed_opportunities, 0);
    assert_eq!(observed.relationships.groups[GROUP].evidence_through, 2);
    assert!(observed.relationships.choice.is_none());
    assert!(writer.writes.lock().unwrap().iter().all(|input| {
        writer_world(input)
            .get("relationship_characterization")
            .is_none()
    }));
}

#[tokio::test]
async fn competing_commits_do_not_accumulate_the_same_opportunity_twice() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_dir, storage) = database().await;
    let session = seed(&storage).await;
    let client = RelationshipClient::default();
    let ready = Arc::new(Barrier::new(2));
    let make = |writer| {
        fixture_runtime(
            storage.clone(),
            writer,
            FakeReviewClient::passing(1),
            relationship_prompts(&runtime_fixture, 1.0, 0.05),
        )
        .unwrap()
        .with_fixture_background(Arc::new(EndpointClient::default()))
        .fixture_client(
            [PlanningTask::Relationships, PlanningTask::InputConstraints],
            Arc::new(client.clone()),
        )
    };
    let left = make(FakeWriter::concurrent(ready.clone()));
    let right = make(FakeWriter::successful(1));
    let pending = left.run_turn(&session.id, "继续看图鉴", "relationship-left");
    tokio::pin!(pending);
    tokio::select! {
        result = &mut pending => panic!("writer completed before release: {result:?}"),
        _ = ready.wait() => {}
    }
    let error = right
        .run_turn(&session.id, "继续翻图鉴", "relationship-right")
        .await
        .unwrap_err();
    assert!(matches!(
        error.downcast_ref::<nekos_storage::Error>(),
        Some(nekos_storage::Error::SessionBusy(_))
    ));
    pending.await.unwrap();
    let current = storage.get_session(&session.id).await.unwrap();
    let committed = planning_state(&storage, &current.boundary()).await.unwrap();
    assert_eq!(storage.history(&session.id).await.unwrap().len(), 2);
    assert_eq!(
        committed.relationships.groups[GROUP].missed_opportunities,
        1
    );
    assert_eq!(committed.relationships.last_advanced_turn, 2);
}

#[tokio::test]
async fn current_relationship_prohibition_blocks_scheduling_but_still_consumes_actual_prose() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_dir, storage) = database().await;
    let session = seed(&storage).await;
    let client = RelationshipClient::default();
    let writer = FakeWriter::new(vec![
        Ok(draft("巧克力：这页的草莓蛋糕好漂亮。")),
        Ok(draft("香草：我最喜欢巧克力这样开心的样子。")),
        Ok(draft("巧克力：我再翻一页。")),
        Ok(draft("香草：这里还有别的蛋糕。")),
    ]);
    let runtime = fixture_runtime(
        storage.clone(),
        writer.clone(),
        FakeReviewClient::passing(4),
        relationship_prompts(&runtime_fixture, 1.0, 0.05),
    )
    .unwrap()
    .with_fixture_background(Arc::new(EndpointClient::default()))
    .fixture_client(
        [PlanningTask::Relationships, PlanningTask::InputConstraints],
        Arc::new(client),
    );
    runtime
        .run_turn(
            &session.id,
            "希望香草说最喜欢巧克力，但这句话还没有发生",
            "relationship-before-prohibition",
        )
        .await
        .unwrap();
    let current = storage.get_session(&session.id).await.unwrap();
    let selected = planning_state(&storage, &current.boundary()).await.unwrap();
    assert_eq!(selected.relationships.groups[GROUP].missed_opportunities, 1);
    assert!(selected.relationships.choice.is_some());

    runtime
        .run_turn(&session.id, BLOCKED_INPUT, "relationship-prohibited")
        .await
        .unwrap();
    let current = storage.get_session(&session.id).await.unwrap();
    let blocked = planning_state(&storage, &current.boundary()).await.unwrap();
    assert_eq!(blocked.relationships.groups[GROUP].missed_opportunities, 1);
    assert!(blocked.relationships.choice.is_none());

    runtime
        .run_turn(
            &session.id,
            BLOCKED_INPUT,
            "relationship-prohibited-observe",
        )
        .await
        .unwrap();
    let current = storage.get_session(&session.id).await.unwrap();
    let observed = planning_state(&storage, &current.boundary()).await.unwrap();
    assert_eq!(observed.relationships.groups[GROUP].missed_opportunities, 0);
    assert_eq!(observed.relationships.groups[GROUP].evidence_through, 3);
    assert!(observed.relationships.choice.is_none());

    runtime
        .run_turn(&session.id, "继续看图鉴", "relationship-allowed-again")
        .await
        .unwrap();
    let current = storage.get_session(&session.id).await.unwrap();
    let resumed = planning_state(&storage, &current.boundary()).await.unwrap();
    assert_eq!(resumed.relationships.groups[GROUP].missed_opportunities, 1);
    assert_eq!(resumed.relationships.choice.as_ref().unwrap().turn, 5);
    let captured_inputs = writer.writes.lock().unwrap();
    assert!(captured_inputs[1..3].iter().all(|input| {
        writer_world(input)
            .get("relationship_characterization")
            .is_none()
    }));
    assert!(
        writer_world(&captured_inputs[3])
            .get("relationship_characterization")
            .is_some()
    );
}
