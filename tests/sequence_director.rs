use nekos::{
    model_client::{GeminiWriterClient, OpenAiCorrectorClient},
    runtime_types::{ArchivedTurn, ContextDraft, Session, TranscriptTurn},
    sequence::*,
};
use serde_json::{Value, json};

fn proposal() -> DirectorResult {
    serde_json::from_str(include_str!("fixtures/sequence-start.json")).unwrap()
}

fn context(count: usize) -> ContextDraft {
    let transcript: Vec<_> = (0..count)
        .map(|i| TranscriptTurn {
            turn: ArchivedTurn {
                id: format!("t{i}"),
                session_id: "s".into(),
                parent_turn_id: i.checked_sub(1).map(|j| format!("t{j}")),
                request_id: format!("r{i}"),
                turn_sequence: i as u64 + 1,
                user_input: format!("input{i}"),
                end_time: "2026-01-01T00:00:00Z".into(),
            },
            narrative: format!("final{i}"),
        })
        .collect();
    ContextDraft {
        session: Session {
            id: "s".into(),
            player_character: "嘉祥".into(),
            scene_id: None,
            parent_session_id: None,
            parent_session_last_turn_id: None,
            last_turn_id: transcript.last().map(|t| t.turn.id.clone()),
            context_revision: 0,
        },
        current_time: "2026-01-01T00:00:00Z".into(),
        scene_context: "游乐园入口".into(),
        character_canon: String::new(),
        transcript,
    }
}

fn evidence(id: &str) -> Evidence {
    Evidence {
        summary: "已建立的期待".into(),
        source_turn_ids: vec![id.into()],
    }
}

#[test]
fn beat_plan_rejects_invalid_cursor_dependencies_and_speculative_results() {
    for case in 0..7 {
        let mut result = proposal();
        let p = result.sequence_proposal.as_mut().unwrap();
        match case {
            0 => p.current_beat_id = "missing".into(),
            1 => p.beat_plan[1].id = p.beat_plan[0].id.clone(),
            2 => p.beat_plan[0].depends_on = Some(p.beat_plan[1].id.clone()),
            3 => p.beat_plan[1].status = BeatStatus::Active,
            4 => p.beat_plan[0].actual_result = Some(evidence("t0")),
            5 => p.beat_plan[0].continuation_logic.clear(),
            _ => {
                p.beat_plan[0].status = BeatStatus::Planned;
                p.beat_plan[1].status = BeatStatus::Active;
                p.current_beat_id = p.beat_plan[1].id.clone();
            }
        }
        assert!(
            result
                .apply(&SequenceState::default(), &context(1), "f".into())
                .is_err(),
            "case {case}"
        );
    }
}

#[test]
fn beat_advances_only_with_committed_completion_and_can_adapt_after_refusal() {
    let state = proposal()
        .apply(&SequenceState::default(), &context(0), "f".into())
        .unwrap();
    let mut result = proposal();
    result.decision = Decision::Continue;
    let p = result.sequence_proposal.as_mut().unwrap();
    p.revision = 2;
    p.beat_plan[0].status = BeatStatus::Completed;
    p.beat_plan[1].status = BeatStatus::Active;
    p.current_beat_id = p.beat_plan[1].id.clone();
    assert!(result.apply(&state, &context(1), "f".into()).is_err());
    result.sequence_proposal.as_mut().unwrap().beat_plan[0].actual_result =
        Some(evidence("future"));
    assert!(result.apply(&state, &context(1), "f".into()).is_err());
    result.sequence_proposal.as_mut().unwrap().beat_plan[0].actual_result = Some(evidence("t0"));
    let advanced = result.apply(&state, &context(1), "f".into()).unwrap();
    assert_eq!(advanced.active.unwrap().current_beat_id, "shared-interest");

    // Current refusal may replace an unperformed path without inventing completion.
    let mut adapted = proposal();
    adapted.decision = Decision::Adapt;
    let p = adapted.sequence_proposal.as_mut().unwrap();
    p.revision = 2;
    p.beat_plan.remove(0);
    p.beat_plan[0].depends_on = None;
    p.beat_plan[0].status = BeatStatus::Active;
    p.current_beat_id = p.beat_plan[0].id.clone();
    assert!(adapted.apply(&state, &context(0), "f".into()).is_ok());
}

#[test]
fn writer_receives_experience_current_beat_and_payoff_intent_not_future_plan() {
    let mut input = String::new();
    append_brief(&mut input, &proposal()).unwrap();
    let value: Value = serde_json::from_str(input.lines().last().unwrap()).unwrap();
    assert_eq!(value["current_beat"]["id"], "map-difference");
    assert!(value["experience_design"]["character_appeal"].is_string());
    assert!(value["writer_brief"]["plant_now"].is_array());
    assert!(value["writer_brief"]["defer"].is_array());
    assert!(value.get("beat_plan").is_none());
    assert!(!input.contains("shared-interest"));
}

#[test]
fn rejects_future_cross_branch_evidence_and_inconsistent_transitions() {
    let mut result = proposal();
    result.observed_update.progress = Some(evidence("future"));
    assert!(
        result
            .apply(&SequenceState::default(), &context(0), "f".into())
            .is_err()
    );
    result.observed_update.progress = None;
    result.decision = Decision::Continue;
    assert!(
        result
            .apply(&SequenceState::default(), &context(0), "f".into())
            .is_err()
    );
    result.decision = Decision::Start;
    result.sequence_proposal.as_mut().unwrap().revision = 2;
    assert!(
        result
            .apply(&SequenceState::default(), &context(0), "f".into())
            .is_err()
    );
}

#[test]
fn replace_and_close_keep_actual_outcomes_separate_from_new_plans() {
    let state = proposal()
        .apply(&SequenceState::default(), &context(0), "f".into())
        .unwrap();
    let mut result = proposal();
    result.decision = Decision::Replace;
    result.reason = "玩家拒绝继续看地图".into();
    result.sequence_proposal.as_mut().unwrap().id = "sequence-two".into();
    result.observed_update.ended_sequences.push(SequenceRecord {
        id: "sequence-one".into(),
        ending: Ending::Abandoned,
        dramatic_function: vec!["共同发现".into()],
        leading_characters: vec!["巧克力".into()],
        interaction_patterns: vec!["兴趣协商".into()],
        emotional_curve: vec!["好奇".into()],
        outcome: evidence("t0"),
    });
    let next = result.apply(&state, &context(1), "f".into()).unwrap();
    assert_eq!(next.recent_sequences[0].ending, Ending::Abandoned);
    assert_eq!(next.active.as_ref().unwrap().id, "sequence-two");
    assert!(next.setups.is_empty());
    result.decision = Decision::Close;
    result.sequence_proposal = None;
    result.observed_update.ended_sequences[0].id = "sequence-two".into();
    result.observed_update.ended_sequences[0].ending = Ending::Completed;
    let closed = result.apply(&next, &context(2), "f".into()).unwrap();
    assert!(closed.active.is_none());
    assert_eq!(closed.recent_sequences.len(), 2);
}

#[test]
fn context_keeps_old_open_setup_sources_and_only_committed_finals() {
    let mut state = SequenceState {
        observed_through_turn_id: Some("t29".into()),
        ..SequenceState::default()
    };
    state.setups.push(Setup {
        id: "setup".into(),
        established: evidence("t0"),
        known_by: vec!["巧克力".into()],
        status: SetupStatus::Open,
        resolution: None,
        possible_payoff: "以后共同尝试".into(),
    });
    let input: Value =
        serde_json::from_str(&director_input(&context(30), &state, "拒绝", "new").unwrap())
            .unwrap();
    let turns = input["committed_turns"].as_array().unwrap();
    assert_eq!(turns.len(), 13);
    assert_eq!(turns[0]["turn_id"], "t0");
    assert_eq!(turns.last().unwrap()["narrative"], "final29");
    assert_eq!(input["configuration_changed"], true);
    assert_eq!(input["current_input_not_yet_committed"], "拒绝");
}

#[test]
fn setups_cannot_be_fabricated_closed_without_evidence_or_silently_deleted() {
    let mut result = proposal();
    result.observed_update.setup_updates.push(Setup {
        id: "s1".into(),
        established: evidence("t0"),
        known_by: vec![],
        status: SetupStatus::Open,
        resolution: None,
        possible_payoff: "later".into(),
    });
    let state = result
        .apply(&SequenceState::default(), &context(1), "f".into())
        .unwrap();
    result.decision = Decision::Continue;
    result.sequence_proposal.as_mut().unwrap().revision = 2;
    result.observed_update.setup_updates.clear();
    let next = result.apply(&state, &context(2), "f".into()).unwrap();
    assert_eq!(next.setups, state.setups);
    assert_eq!(next.no_progress_turns, 1);
    let mut closed = state.setups[0].clone();
    closed.status = SetupStatus::PaidOff;
    result.observed_update.setup_updates.push(closed);
    assert!(result.apply(&state, &context(2), "f".into()).is_err());
    result.observed_update.setup_updates[0].resolution = Some(evidence("t1"));
    assert!(result.apply(&state, &context(2), "f".into()).is_ok());
}

fn mock_http(response: Value) -> (String, std::thread::JoinHandle<Value>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let handle = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(std::time::Duration::from_secs(10)))
            .unwrap();
        let mut bytes = Vec::new();
        let mut chunk = [0; 4096];
        let (offset, length) = loop {
            let n = socket.read(&mut chunk).unwrap();
            assert!(n > 0);
            bytes.extend_from_slice(&chunk[..n]);
            if let Some(end) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                let header = String::from_utf8_lossy(&bytes[..end]);
                let length = header
                    .lines()
                    .find_map(|l| {
                        l.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|s| s.trim().parse::<usize>().unwrap())
                    })
                    .unwrap();
                break (end + 4, length);
            }
        };
        while bytes.len() < offset + length {
            let n = socket.read(&mut chunk).unwrap();
            assert!(n > 0);
            bytes.extend_from_slice(&chunk[..n]);
        }
        let request = serde_json::from_slice(&bytes[offset..offset + length]).unwrap();
        let body = response.to_string();
        write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
        request
    });
    (url, handle)
}

#[tokio::test]
async fn activity_planner_http_adapters_use_activity_schema() {
    use nekos::activity_planner::{ActivityPlannerClient, PlannerOutput};
    let fixture: PlannerOutput =
        serde_json::from_str(include_str!("fixtures/activity-view.json")).unwrap();
    let (url, request) = mock_http(
        json!({"status":"completed","output":[{"content":[{"type":"output_text","text":serde_json::to_string(&fixture).unwrap()}]}],
        "usage":{"input_tokens":10,"output_tokens":5,"total_tokens":15}}),
    );
    let openai = OpenAiCorrectorClient::new(
        "fake".into(),
        &url,
        "planner".into(),
        1,
        String::new(),
        "medium".into(),
    )
    .unwrap();
    assert_eq!(
        openai.plan("activities", "view").await.unwrap().value,
        fixture
    );
    let request = request.join().unwrap();
    assert!(
        request
            .pointer("/text/format/schema/properties/phase")
            .is_some()
    );
    assert!(
        request
            .pointer("/text/format/schema/properties/sequence_proposal")
            .is_none()
    );
    let (url, request) = mock_http(
        json!({"candidates":[{"finishReason":"STOP","content":{"role":"model","parts":[{"text":serde_json::to_string(&fixture).unwrap()}]}}],
        "usageMetadata":{"promptTokenCount":10,"candidatesTokenCount":5,"totalTokenCount":15}}),
    );
    let gemini = GeminiDirector {
        client: GeminiWriterClient::new_with_network(
            "fake".into(),
            &url,
            "gemini-2.5-flash",
            1,
            None,
            None,
        )
        .unwrap(),
        thinking_enabled: false,
    };
    assert_eq!(
        gemini.plan("activities", "view").await.unwrap().value,
        fixture
    );
    assert!(
        request
            .join()
            .unwrap()
            .pointer("/generationConfig/responseJsonSchema/properties/phase")
            .is_some()
    );

    let (url, request) = mock_http(json!({
        "choices": [{
            "finish_reason": "stop",
            "message": {"content": serde_json::to_string(&fixture).unwrap()}
        }],
        "usage": {"prompt_tokens": 10, "completion_tokens": 5, "total_tokens": 15}
    }));
    let openrouter = OpenAiCorrectorClient::new(
        "fake".into(),
        &url,
        "deepseek/deepseek-v4.1-flash".into(),
        1,
        String::new(),
        "none".into(),
    )
    .unwrap()
    .with_openrouter_provider("io-net".into())
    .unwrap();
    assert_eq!(
        openrouter.plan("activities", "view").await.unwrap().value,
        fixture
    );
    let request = request.join().unwrap();
    assert_eq!(request["max_tokens"], 8_192);
    assert_eq!(request["reasoning"]["enabled"], false);
}

#[tokio::test]
async fn gemini_director_uses_independent_structured_schema_and_thinking() {
    let (url, request) = mock_http(
        json!({"candidates":[{"finishReason":"STOP","content":{"role":"model","parts":[{"text":serde_json::to_string(&proposal()).unwrap()}]}}],
        "usageMetadata":{"promptTokenCount":10,"candidatesTokenCount":5,"totalTokenCount":15}}),
    );
    let director = GeminiDirector {
        client: GeminiWriterClient::new_with_network(
            "fake-key".into(),
            &url,
            "gemini-2.5-flash",
            1,
            None,
            None,
        )
        .unwrap(),
        thinking_enabled: false,
    };
    let output = director.direct("director-only", "scene").await.unwrap();
    assert_eq!(output.value, proposal());
    assert_eq!(output.usage.input_tokens, 10);
    let request = request.join().unwrap();
    assert!(
        request
            .pointer("/generationConfig/responseJsonSchema/properties/sequence_proposal")
            .is_some()
    );
    assert_eq!(
        request.pointer("/generationConfig/thinkingConfig/thinkingBudget"),
        Some(&json!(0))
    );
    assert_eq!(
        request["systemInstruction"]["parts"][0]["text"],
        "director-only"
    );
}

#[tokio::test]
async fn openai_director_uses_independent_instructions_and_schema() {
    let (url, request) = mock_http(
        json!({"status":"completed","output":[{"content":[{"type":"output_text","text":serde_json::to_string(&proposal()).unwrap()}]}],
        "usage":{"input_tokens":10,"output_tokens":5,"total_tokens":15}}),
    );
    let director = OpenAiCorrectorClient::new(
        "fake-key".into(),
        &url,
        "director-model".into(),
        1,
        "unused critic".into(),
        "medium".into(),
    )
    .unwrap();
    let output = director.direct("director-only", "scene").await.unwrap();
    assert_eq!(output.value, proposal());
    assert_eq!(output.usage.input_tokens, 10);
    let request = request.join().unwrap();
    assert_eq!(request["model"], "director-model");
    assert_eq!(request["instructions"], "director-only");
    assert!(
        request
            .pointer("/text/format/schema/properties/sequence_proposal")
            .is_some()
    );
}

#[tokio::test]
async fn openrouter_director_pins_provider_and_injects_schema_contract() {
    let (url, request) = mock_http(json!({
        "choices": [{
            "finish_reason": "stop",
            "message": {"content": serde_json::to_string(&proposal()).unwrap()}
        }],
        "usage": {"prompt_tokens": 10, "completion_tokens": 5, "total_tokens": 15}
    }));
    let director = OpenAiCorrectorClient::new(
        "fake-key".into(),
        &url,
        "deepseek/deepseek-v4.1-flash".into(),
        1,
        String::new(),
        "none".into(),
    )
    .unwrap()
    .with_openrouter_provider("io-net".into())
    .unwrap();

    assert_eq!(
        director
            .direct("director-only", "scene")
            .await
            .unwrap()
            .value,
        proposal()
    );
    assert_eq!(director.backend_name(), "openrouter");
    let request = request.join().unwrap();
    assert_eq!(request["provider"]["only"], json!(["io-net"]));
    assert_eq!(request["provider"]["allow_fallbacks"], false);
    assert_eq!(request["provider"]["require_parameters"], true);
    assert_eq!(request["reasoning"]["enabled"], false);
    assert_eq!(request["max_tokens"], 8_192);
    assert_eq!(request["response_format"]["type"], "json_object");
    assert!(
        request["messages"][0]["content"]
            .as_str()
            .unwrap()
            .contains("sequence_proposal")
    );
}
